//! Recap of a year, or of the whole period: net worth at both ends, inflows and outflows,
//! evolution of each account, position and loan, budgets month by month (RUST/12-recap.md).

use std::collections::BTreeSet;

use rust_decimal::RoundingStrategy;

use crate::analytics::budgets::{self, BudgetYearSummary};
use crate::analytics::loans;
use crate::analytics::valuation::{self, BreakdownKey, NetWorth};
use crate::dates::{add_days, add_months, months_between};
use crate::ids::{AccountId, AssetId, LoanId, OwnerId};
use crate::model::TradeSide;
use crate::ownership;
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money, YearMonth};

/// The period of a recap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecapPeriod {
    /// From the first data to today.
    All,
    Year(i16),
}

/// Filters of the Recap and Holdings pages (route parameters).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecapFilter {
    /// `None`: the current year.
    pub period: Option<RecapPeriod>,
    pub owner: Option<Holder>,
}

/// Years having data (transactions, balances or prices), oldest first.
pub fn recap_years(s: &Snapshot) -> Vec<i16> {
    let mut years = BTreeSet::new();
    // Transactions are sorted by date: test each year between the first and the last.
    if let (Some(first), Some(last)) = (s.txs.first_date(), s.txs.last_date()) {
        for year in first.year()..=last.year() {
            let from = jiff::civil::date(year, 1, 1);
            let to = jiff::civil::date(year + 1, 1, 1);
            if !s.txs.range(from, to).is_empty() {
                years.insert(year);
            }
        }
    }
    for account in &s.accounts {
        years.extend(
            s.balances_of(account.id)
                .iter()
                .map(|point| point.date.year()),
        );
    }
    for asset in &s.assets {
        years.extend(s.quotes_of(asset.id).iter().map(|point| point.date.year()));
    }
    years.into_iter().collect()
}

/// First date having data (transaction, balance or price).
fn first_data_date(s: &Snapshot) -> Option<Date> {
    let balances = s
        .accounts
        .iter()
        .filter_map(|account| s.balances_of(account.id).first().map(|point| point.date));
    let prices = s
        .assets
        .iter()
        .filter_map(|asset| s.quotes_of(asset.id).first().map(|point| point.date));
    s.txs
        .first_date()
        .into_iter()
        .chain(balances)
        .chain(prices)
        .min()
}

/// [start, end] of the period: a year stops at today; "All" starts at the first data.
/// `None` when the period has not started yet or there is no data at all.
pub fn period_bounds(s: &Snapshot, period: RecapPeriod, today: Date) -> Option<(Date, Date)> {
    let (start, end) = match period {
        RecapPeriod::Year(year) => (
            jiff::civil::date(year, 1, 1),
            jiff::civil::date(year, 12, 31).min(today),
        ),
        RecapPeriod::All => (first_data_date(s)?, today),
    };
    (start <= end).then_some((start, end))
}

/// Months of the period, up to the current month included (averages, budgets).
pub fn period_months(s: &Snapshot, period: RecapPeriod, today: Date) -> Vec<YearMonth> {
    match period_bounds(s, period, today) {
        Some((start, end)) => YearMonth::range_inclusive(YearMonth::of(start), YearMonth::of(end)),
        None => Vec::new(),
    }
}

/// Inflows and outflows of the period (RUST/12; savings split added later).
///
/// Savings are computed **by difference** (income − spending), so that nothing is counted
/// twice: transactions of "Épargne" categories and the principal part of loan payments are
/// taken out of spending, which makes them savings. Asset purchases are only shown beside
/// (`assets_bought`): they may be paid with that same money.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InOut {
    /// Credits of the `income` categories.
    pub income: Money,
    /// Current spending: −(Σ of the other transactions, any sign), without the "Épargne"
    /// categories and without the principal of the loan payments.
    pub spending: Money,
    /// income − spending: what was put aside.
    pub savings: Money,
    /// savings / income, in % (when there is income).
    pub savings_rate: Option<f64>,
    /// Money put aside through "Épargne" categories (−Σ, positive when money left).
    pub savings_transfers: Money,
    /// Principal part of the loan payments linked to a transaction (RUST/16).
    pub loan_principal: Money,
    /// Net purchases of assets in EUR (buys + fees − sales), from the trades.
    pub assets_bought: Money,
    /// Number of months of the period (at least 1).
    pub months: u32,
    /// Monthly averages, rounded to the cent (half to even).
    pub income_monthly: Money,
    pub spending_monthly: Money,
    pub savings_monthly: Money,
}

/// What an evolution is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntityKind {
    Account,
    Asset,
    Loan,
}

impl EntityKind {
    pub const ALL: [EntityKind; 3] = [EntityKind::Account, EntityKind::Asset, EntityKind::Loan];

    pub fn i18n_key(self) -> &'static str {
        match self {
            EntityKind::Account => "recap.kind_accounts",
            EntityKind::Asset => "recap.kind_assets",
            EntityKind::Loan => "recap.kind_loans",
        }
    }
}

/// First and last value of an account, a position (owner, asset) or a loan in the period.
/// Values × the filtered owner's share; loans are negative (debts).
#[derive(Debug, Clone, PartialEq)]
pub struct EntityEvolution {
    pub kind: EntityKind,
    pub kind_type: BreakdownKey,
    pub account_id: Option<AccountId>,
    pub asset_id: Option<AssetId>,
    pub loan_id: Option<LoanId>,
    /// Holder of a position (one line per owner and asset).
    pub owner_id: Option<OwnerId>,
    pub first_date: Date,
    pub first_value: Money,
    pub last_date: Date,
    pub last_value: Money,
    pub diff: Money,
    /// diff / first × 100; `None` when first is zero, and for loans.
    pub pct: Option<f64>,
}

/// Sum of the first and last values of some entities.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroupEvolution {
    pub first_value: Money,
    pub last_value: Money,
    pub diff: Money,
    pub pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recap {
    pub period: RecapPeriod,
    pub start: Date,
    pub end: Date,
    /// On the day before the start.
    pub net_worth_start: NetWorth,
    /// On the end day.
    pub net_worth_end: NetWorth,
    pub in_out: InOut,
    /// Largest last value first.
    pub entities: Vec<EntityEvolution>,
    /// Accounts, assets, loans (those present).
    pub by_kind: Vec<(EntityKind, GroupEvolution)>,
    /// In the stable type order.
    pub by_kind_type: Vec<(BreakdownKey, GroupEvolution)>,
    /// Every entity: with loans, the evolution of the net worth.
    pub total: GroupEvolution,
    pub budgets: Vec<BudgetYearSummary>,
}

pub fn recap(
    s: &Snapshot,
    period: RecapPeriod,
    owner: Option<Holder>,
    today: Date,
) -> Option<Recap> {
    let (start, end) = period_bounds(s, period, today)?;
    let months = period_months(s, period, today);

    let mut entities = account_evolutions(s, start, end, owner);
    entities.extend(position_evolutions(s, start, end, owner));
    entities.extend(loan_evolutions(s, start, end, owner));
    entities.sort_by_key(|entity| std::cmp::Reverse(entity.last_value));

    let by_kind = EntityKind::ALL
        .into_iter()
        .filter_map(|kind| {
            let members: Vec<&EntityEvolution> = entities
                .iter()
                .filter(|entity| entity.kind == kind)
                .collect();
            (!members.is_empty()).then(|| (kind, group(&members)))
        })
        .collect();
    let mut keys: Vec<BreakdownKey> = entities.iter().map(|entity| entity.kind_type).collect();
    keys.sort_by_key(|key| key.stable_index());
    keys.dedup();
    let by_kind_type = keys
        .into_iter()
        .map(|key| {
            let members: Vec<&EntityEvolution> = entities
                .iter()
                .filter(|entity| entity.kind_type == key)
                .collect();
            (key, group(&members))
        })
        .collect();
    let total = group(&entities.iter().collect::<Vec<_>>());

    Some(Recap {
        period,
        start,
        end,
        net_worth_start: valuation::net_worth_at(s, add_days(start, -1), owner),
        net_worth_end: valuation::net_worth_at(s, end, owner),
        in_out: in_out(s, start, end, months.len(), owner),
        entities,
        by_kind,
        by_kind_type,
        total,
        budgets: budgets::budget_summaries(s, &months, owner),
    })
}

/// Inflows and outflows between two dates (both included), as in the Recap: used by the
/// projection (RUST/26a) to measure the savings of the last 12 months.
pub fn in_out_between(s: &Snapshot, start: Date, end: Date, owner: Option<Holder>) -> InOut {
    let months = months_between(start, crate::dates::add_days(end, 1)).max(1) as usize;
    in_out(s, start, end, months, owner)
}

fn in_out(s: &Snapshot, start: Date, end: Date, months: usize, owner: Option<Holder>) -> InOut {
    let end_exclusive = add_days(end, 1);
    let mut income = Money::ZERO;
    let mut out_sum = Money::ZERO;
    let mut savings_sum = Money::ZERO;
    for tx in s.txs.range(start, end_exclusive) {
        let (Some(share), Some(amount)) = (s.account_share(tx.account_id, owner), s.tx_amount(tx))
        else {
            continue;
        };
        let amount = share.apply(amount);
        let category = tx.category_id.and_then(|id| s.category(id));
        // "Transfer": money moved between one's own accounts, neither income nor spending
        // (a deferred card's monthly debit, whose detail is on the card account).
        if category.is_some_and(|c| c.transfer) {
            continue;
        }
        if category.is_some_and(|c| c.income) {
            if amount.is_positive() {
                income += amount;
            }
        } else if category.is_some_and(|c| c.investment) {
            savings_sum += amount;
        } else {
            out_sum += amount;
        }
    }
    let loan_principal = loan_principal(s, start, end, owner);
    let assets_bought = assets_bought(s, start, end, owner);
    let months = months.max(1) as u32;
    // The principal of a loan payment was counted in `out_sum` (its debit): taken out.
    let spending = -out_sum - loan_principal;
    let savings = income - spending;
    let savings_rate = income
        .is_positive()
        .then(|| savings.cents() as f64 * 100. / income.cents() as f64);
    InOut {
        income,
        spending,
        savings,
        savings_rate,
        savings_transfers: -savings_sum,
        loan_principal,
        assets_bought,
        months,
        income_monthly: average(income, months),
        spending_monthly: average(spending, months),
        savings_monthly: average(savings, months),
    }
}

/// Principal part of the loan payments dated in the period and linked to a transaction (the
/// debit counted in the spending), at the share of the transaction's account.
fn loan_principal(s: &Snapshot, start: Date, end: Date, owner: Option<Holder>) -> Money {
    let mut total = Money::ZERO;
    for loan in &s.loans {
        let schedule = loans::amortization(loan, end);
        for payment in s.payments_of(loan.id) {
            if payment.date < start || payment.date > end {
                continue;
            }
            let Some(tx) = payment.tx_id.and_then(|id| s.txs.get(id)) else {
                continue;
            };
            let Some(share) = s.account_share(tx.account_id, owner) else {
                continue;
            };
            let month = YearMonth::of(payment.date);
            let Some(row) = schedule.iter().find(|row| YearMonth::of(row.date) == month) else {
                continue;
            };
            // Never more than what was paid (a partial payment). In the loan's currency, then
            // converted at the rate of the payment's day.
            let principal = row.principal.min(payment.amount);
            if let Some(principal) = s.convert(principal, &loan.currency, payment.date) {
                total += share.apply(principal);
            }
        }
    }
    total
}

/// Net purchases of assets over the period: buys (quantity × price + fees) minus sales
/// (quantity × price − fees), at the owner's share (dividends are not purchases), each converted to the reference currency at
/// the rate of its day (a trade without rate is left out).
fn assets_bought(s: &Snapshot, start: Date, end: Date, owner: Option<Holder>) -> Money {
    let mut total = Decimal::ZERO;
    for trade in &s.trades {
        if trade.date < start || trade.date > end {
            continue;
        }
        let Some(rate) = s.fx_rate(&trade.currency, s.reference_currency(), trade.date) else {
            continue;
        };
        let Some(share) = s.share_for(&trade.owners, owner) else {
            continue;
        };
        let gross = trade.quantity * trade.price;
        let fees = trade.fees.to_decimal();
        let net = match trade.side {
            TradeSide::Buy => gross + fees,
            TradeSide::Sell => -(gross - fees),
            TradeSide::Dividend => continue,
        };
        total += share.apply_decimal(net) * rate;
    }
    Money::try_from_decimal(total).unwrap_or_default()
}

/// total / months, rounded to the cent, half to even.
fn average(total: Money, months: u32) -> Money {
    let cents = (Decimal::from(total.cents()) / Decimal::from(months))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointNearestEven);
    Money::from_cents(cents.try_into().unwrap_or(0))
}

fn evolution(
    kind: EntityKind,
    kind_type: BreakdownKey,
    (first_date, first_value): (Date, Money),
    (last_date, last_value): (Date, Money),
) -> EntityEvolution {
    let diff = last_value - first_value;
    EntityEvolution {
        kind,
        kind_type,
        account_id: None,
        asset_id: None,
        loan_id: None,
        owner_id: None,
        first_date,
        first_value,
        last_date,
        last_value,
        diff,
        pct: if kind == EntityKind::Loan {
            None
        } else {
            pct(diff, first_value)
        },
    }
}

fn pct(diff: Money, first: Money) -> Option<f64> {
    (!first.is_zero()).then(|| diff.to_f64() / first.to_f64() * 100.)
}

fn group(members: &[&EntityEvolution]) -> GroupEvolution {
    let first_value: Money = members.iter().map(|entity| entity.first_value).sum();
    let last_value: Money = members.iter().map(|entity| entity.last_value).sum();
    let diff = last_value - first_value;
    // Loans only: a percentage of a negative amount would be misleading (like for each loan).
    let only_loans = members.iter().all(|entity| entity.kind == EntityKind::Loan);
    GroupEvolution {
        first_value,
        last_value,
        diff,
        pct: if only_loans {
            None
        } else {
            pct(diff, first_value)
        },
    }
}

/// First and last balance of each account in the period, while it is open; in the reference
/// currency at the rate of each balance's date (balances without rate are skipped). Accounts
/// holding assets are left out: their assets have their own evolutions (RUST/33).
fn account_evolutions(
    s: &Snapshot,
    start: Date,
    end: Date,
    owner: Option<Holder>,
) -> Vec<EntityEvolution> {
    s.accounts
        .iter()
        .filter(|account| !s.holds_assets(account.id))
        .filter_map(|account| {
            let share = s.share_for(&account.owners, owner)?;
            let mut points = s
                .balances_of(account.id)
                .iter()
                .filter(|point| point.date >= start && point.date <= end)
                .filter(|point| account.is_open_at(point.date))
                .filter_map(|point| {
                    let value =
                        s.convert(share.apply(point.amount), &account.currency, point.date)?;
                    Some((point.date, value))
                });
            let first = points.next()?;
            let last = points.next_back().unwrap_or(first);
            let mut entity = evolution(
                EntityKind::Account,
                BreakdownKey::Account(account.account_type),
                first,
                last,
            );
            entity.account_id = Some(account.id);
            Some(entity)
        })
        .collect()
}

/// One line per (owner, asset): values at the price dates of the period where the owner holds
/// a non-zero quantity (prices in any currency, converted at the rate of their date).
fn position_evolutions(
    s: &Snapshot,
    start: Date,
    end: Date,
    owner: Option<Holder>,
) -> Vec<EntityEvolution> {
    let mut entities = Vec::new();
    for asset in &s.assets {
        let trades = s.trades_of(asset.id);
        let holders: BTreeSet<OwnerId> = trades
            .iter()
            .flat_map(|trade| trade.owners.iter().map(|share| share.owner_id))
            .filter(|holder| s.includes(owner, *holder))
            .collect();
        let prices = s.quotes_of(asset.id);
        let from = prices.partition_point(|price| price.date < start);
        let to = prices.partition_point(|price| price.date <= end);
        for holder in holders {
            // Quantity held, advanced trade by trade as the price dates go by.
            let mut quantity = Decimal::ZERO;
            let mut next_trade = 0;
            let mut first: Option<(Date, Money)> = None;
            let mut last: Option<(Date, Money)> = None;
            for price in &prices[from..to] {
                while next_trade < trades.len() && trades[next_trade].date <= price.date {
                    let trade = &trades[next_trade];
                    if let Some(share) = ownership::share_of_owner(&trade.owners, holder) {
                        quantity += share.apply_decimal(trade.signed_quantity());
                    }
                    next_trade += 1;
                }
                if quantity.is_zero() {
                    continue;
                }
                let Some(unit) = s.convert_price(price.price, &price.currency, price.date) else {
                    continue;
                };
                let value = Money::try_from_decimal(quantity * unit).unwrap_or(Money::ZERO);
                first.get_or_insert((price.date, value));
                last = Some((price.date, value));
            }
            if let (Some(first), Some(last)) = (first, last) {
                let mut entity = evolution(
                    EntityKind::Asset,
                    BreakdownKey::Asset(asset.asset_type),
                    first,
                    last,
                );
                entity.asset_id = Some(asset.id);
                entity.owner_id = Some(holder);
                entities.push(entity);
            }
        }
    }
    entities
}

/// Loans owed during part of the period, as negative values (principal still owed).
fn loan_evolutions(
    s: &Snapshot,
    start: Date,
    end: Date,
    owner: Option<Holder>,
) -> Vec<EntityEvolution> {
    s.loans
        .iter()
        .filter_map(|loan| {
            let share = s.share_for(&loan.owners, owner)?;
            if loan.term_months == 0 {
                return None;
            }
            let last_installment = add_months(loan.start_date, loan.term_months as i32 - 1);
            if loan.start_date > end || last_installment < start {
                return None;
            }
            // Started before the period: what was owed on the day before it.
            let first = if loan.start_date < start {
                (start, loans::remaining_at(loan, add_days(start, -1)))
            } else {
                (loan.start_date, loans::remaining_at(loan, loan.start_date))
            };
            let last_date = end.min(last_installment);
            let last = (last_date, loans::remaining_at(loan, last_date));
            // In the reference currency at the rate of each date.
            let first = (first.0, s.convert(first.1, &loan.currency, first.0)?);
            let last = (last.0, s.convert(last.1, &loan.currency, last.0)?);
            let mut entity = evolution(
                EntityKind::Loan,
                BreakdownKey::Loans,
                (first.0, -share.apply(first.1)),
                (last.0, -share.apply(last.1)),
            );
            entity.loan_id = Some(loan.id);
            Some(entity)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, AssetType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    fn today() -> Date {
        date(2025, 6, 15)
    }

    fn base() -> SnapshotBuilder {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account(1, 1, AccountType::Checking)
            .account_shared(2, &[(1, 5000), (2, 5000)], AccountType::Savings)
            .category(1, "Salaire")
            .category_flags(1, false, true, false)
            .category(2, "Courses")
            .category(3, "Restaurant")
    }

    #[test]
    fn years_union_the_three_sources() {
        let s = base()
            .tx(1, date(2022, 5, 1), -100, None)
            .tx(1, date(2025, 1, 1), -100, None)
            .balance(1, date(2023, 1, 1), 100)
            .asset(1, AssetType::Etf, "World")
            .price(1, date(2025, 2, 1), "10")
            .price(1, date(2021, 2, 1), "10")
            .build();
        assert_eq!(recap_years(&s), [2021, 2022, 2023, 2025]);
    }

    #[test]
    fn period_bounds_and_months() {
        let s = base().tx(1, date(2023, 11, 20), -100, None).build();
        assert_eq!(
            period_months(&s, RecapPeriod::Year(2024), today()).len(),
            12
        );
        let current = period_months(&s, RecapPeriod::Year(2025), today());
        assert_eq!(
            (current.len(), current.last()),
            (6, Some(&YearMonth::new(2025, 6)))
        );
        assert_eq!(
            period_bounds(&s, RecapPeriod::Year(2025), today()),
            Some((date(2025, 1, 1), today()))
        );
        let all = period_months(&s, RecapPeriod::All, today());
        assert_eq!(
            (all.first(), all.len()),
            (Some(&YearMonth::new(2023, 11)), 20)
        );
        assert_eq!(period_bounds(&s, RecapPeriod::Year(2026), today()), None);
    }

    #[test]
    fn in_out_counts_refunds_against_spending() {
        let s = base()
            .tx(1, date(2024, 1, 5), 300_000, Some(1))
            .tx(1, date(2024, 2, 5), -100_000, Some(2))
            .tx(1, date(2024, 3, 5), 10_000, Some(2))
            .tx(1, date(2024, 3, 6), -1, None)
            .build();
        let recap = recap(&s, RecapPeriod::Year(2024), None, today()).unwrap();
        let in_out = recap.in_out;
        assert_eq!(in_out.income.cents(), 300_000);
        assert_eq!(
            in_out.spending.cents(),
            90_001,
            "the refund reduces the spending"
        );
        assert_eq!(in_out.savings.cents(), 209_999);
        assert_eq!(in_out.months, 12);
        assert_eq!(
            in_out.spending_monthly.cents(),
            7_500,
            "90 001 / 12 = 7 500.08"
        );
        assert_eq!(in_out.income_monthly.cents(), 25_000);
    }

    #[test]
    fn savings_categories_loan_principal_and_assets_bought() {
        use crate::model::{AssetType, TradeSide};
        let s = base()
            .category(4, "Investissement")
            .category_investment(4)
            .asset(1, AssetType::Etf, "World")
            .tx(1, date(2024, 1, 5), 300_000, Some(1)) // salary
            .tx(1, date(2024, 1, 6), -100_000, Some(2)) // groceries
            .tx(1, date(2024, 1, 7), -50_000, Some(4)) // to the brokerage account
            // 12 000 € over 12 months at 0 %: 1 000 € of principal a month.
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2024, 1, 1), 12)
            .tx(1, date(2024, 2, 1), -100_000, None)
            .loan_payment_of_last_tx(1)
            .trade_with_fees(1, 1, date(2024, 3, 1), TradeSide::Buy, "2", "100", 100)
            .trade_with_fees(1, 1, date(2024, 4, 1), TradeSide::Sell, "1", "150", 100)
            .build();
        let in_out = recap(&s, RecapPeriod::Year(2024), None, today())
            .unwrap()
            .in_out;
        assert_eq!(in_out.income.cents(), 300_000);
        // Groceries only: the transfer is savings, the loan payment is all principal.
        assert_eq!(in_out.spending.cents(), 100_000);
        assert_eq!(in_out.savings.cents(), 200_000);
        assert_eq!(in_out.savings_transfers.cents(), 50_000);
        assert_eq!(in_out.loan_principal.cents(), 100_000);
        // 2 × 100 + 1 − (150 − 1) = 52 €, shown beside (not added to the savings).
        assert_eq!(in_out.assets_bought.cents(), 5_200);
        assert_eq!(in_out.savings_rate.map(|r| r.round()), Some(67.));
    }

    #[test]
    fn a_year_in_dollars_and_euros() {
        use crate::model::{AssetType, TradeSide};
        // 1 $ = 0.90 € all year; a loan in dollars, an ETF bought in dollars.
        let s = base()
            .account(3, 1, AccountType::Checking)
            .account_currency(3, "USD")
            .asset(1, AssetType::Etf, "S&P 500")
            .fx_rate("USD", date(2024, 1, 1), "0.9")
            .tx(1, date(2024, 1, 5), 300_000, Some(1)) // salary in euros
            .tx(3, date(2024, 1, 6), -100_000, Some(2)) // groceries: 1 000 $
            .last_tx_currency("USD")
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2024, 1, 1), 12)
            .loan_currency(1, "USD")
            .tx(3, date(2024, 2, 1), -100_000, None) // installment: 1 000 $
            .last_tx_currency("USD")
            .loan_payment_of_last_tx(1)
            .trade(1, 1, date(2024, 3, 1), TradeSide::Buy, "2", "100")
            .last_trade_currency("USD")
            .build();
        let in_out = recap(&s, RecapPeriod::Year(2024), None, today())
            .unwrap()
            .in_out;
        assert_eq!(in_out.income.cents(), 300_000);
        // 900 € of groceries; the installment is all principal (900 € out, 900 € back).
        assert_eq!(in_out.spending.cents(), 90_000);
        assert_eq!(in_out.loan_principal.cents(), 90_000);
        assert_eq!(in_out.assets_bought.cents(), 18_000);
    }

    #[test]
    fn account_entities_use_first_and_last_balance_while_open() {
        let s = base()
            .account(3, 1, AccountType::Checking)
            .account_closed(3, date(2024, 6, 1))
            .balance(1, date(2023, 12, 31), 1)
            .balance(1, date(2024, 2, 1), 10_000)
            .balance(1, date(2024, 9, 1), 15_000)
            .balance(3, date(2024, 1, 1), 500)
            .balance(3, date(2024, 7, 1), 0)
            .build();
        let recap = recap(&s, RecapPeriod::Year(2024), None, today()).unwrap();
        let account = |id| {
            recap
                .entities
                .iter()
                .find(|entity| entity.account_id == Some(id))
        };
        let checking = account(1).unwrap();
        assert_eq!(
            (checking.first_date, checking.first_value.cents()),
            (date(2024, 2, 1), 10_000)
        );
        assert_eq!(
            (checking.last_date, checking.diff.cents()),
            (date(2024, 9, 1), 5_000)
        );
        assert_eq!(checking.pct, Some(50.));
        let closed = account(3).unwrap();
        assert_eq!(
            closed.last_date,
            date(2024, 1, 1),
            "no point after the closing"
        );
        assert!(account(2).is_none(), "no balance: no line");
    }

    #[test]
    fn position_entities_skip_dates_without_quantity() {
        let s = base()
            .asset(1, AssetType::Etf, "World")
            .price(1, date(2024, 1, 10), "10")
            .price(1, date(2024, 3, 10), "20")
            .price(1, date(2024, 5, 10), "30")
            .price(1, date(2024, 7, 10), "40")
            .trade(1, 1, date(2024, 2, 1), TradeSide::Buy, "5", "10")
            .trade(1, 1, date(2024, 6, 1), TradeSide::Sell, "5", "35")
            .build();
        let recap = recap(&s, RecapPeriod::Year(2024), None, today()).unwrap();
        let position = recap
            .entities
            .iter()
            .find(|entity| entity.asset_id == Some(1))
            .unwrap();
        assert_eq!(position.owner_id, Some(1));
        assert_eq!(
            (position.first_date, position.first_value.cents()),
            (date(2024, 3, 10), 10_000)
        );
        assert_eq!(
            (position.last_date, position.last_value.cents()),
            (date(2024, 5, 10), 15_000)
        );
    }

    #[test]
    fn loan_entities_are_negative_and_bounded() {
        let s = base()
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2023, 7, 1), 24)
            .loan(2, &[(1, 10_000)], 120_000, "0", date(2024, 4, 1), 12)
            .build();
        let y2024 = recap(&s, RecapPeriod::Year(2024), None, today()).unwrap();
        let loan = |recap: &Recap, id| {
            recap
                .entities
                .iter()
                .find(|entity| entity.loan_id == Some(id))
                .cloned()
        };
        let old = loan(&y2024, 1).unwrap();
        // Owed on 2023-12-31: 6 installments of 500 € paid → 9 000 €.
        assert_eq!(
            (old.first_date, old.first_value.cents()),
            (date(2024, 1, 1), -900_000)
        );
        assert_eq!(
            old.last_value.cents(),
            -300_000,
            "after the December installment"
        );
        assert_eq!(
            old.diff.cents(),
            600_000,
            "repaying is a positive evolution"
        );
        assert_eq!(old.pct, None);
        let (_, loans) = y2024
            .by_kind
            .iter()
            .find(|(kind, _)| *kind == EntityKind::Loan)
            .unwrap();
        assert_eq!(loans.pct, None, "no percentage for a group of debts");
        let new = loan(&y2024, 2).unwrap();
        assert_eq!(new.first_date, date(2024, 4, 1));
        // Last installment due in 2025-06: absent from 2026 (period ends today, 2026 not started).
        let later = recap(&s, RecapPeriod::Year(2026), None, date(2026, 3, 1)).unwrap();
        assert!(loan(&later, 1).is_none() && loan(&later, 2).is_none());
    }

    #[test]
    fn all_takes_one_first_and_last_point_over_the_whole_period() {
        let s = base()
            .balance(1, date(2023, 1, 1), 1_000)
            .balance(1, date(2023, 12, 1), 5_000)
            .balance(1, date(2024, 1, 1), 2_000)
            .balance(1, date(2025, 3, 1), 3_000)
            .build();
        let all = recap(&s, RecapPeriod::All, None, today()).unwrap();
        let account = &all.entities[0];
        assert_eq!(
            (account.first_value.cents(), account.last_value.cents()),
            (1_000, 3_000)
        );
        assert_eq!(all.start, date(2023, 1, 1));
    }

    #[test]
    fn groups_and_total() {
        let s = base()
            .balance(1, date(2024, 1, 1), 10_000)
            .balance(1, date(2024, 12, 1), 20_000)
            .balance(2, date(2024, 1, 1), 0)
            .balance(2, date(2024, 12, 1), 4_000)
            .build();
        let recap = recap(&s, RecapPeriod::Year(2024), None, today()).unwrap();
        assert_eq!(recap.by_kind.len(), 1);
        let (kind, accounts) = recap.by_kind[0];
        assert_eq!(
            (kind, accounts.diff.cents(), accounts.pct),
            (EntityKind::Account, 14_000, Some(140.))
        );
        let savings = recap
            .by_kind_type
            .iter()
            .find(|(key, _)| *key == BreakdownKey::Account(AccountType::Savings))
            .unwrap()
            .1;
        assert_eq!(savings.pct, None, "initial value of zero");
        assert_eq!(recap.total.last_value.cents(), 24_000);
        // Owner filter: Eva holds half of the savings account only.
        let eva =
            super::recap(&s, RecapPeriod::Year(2024), Some(Holder::Owner(2)), today()).unwrap();
        assert_eq!(eva.total.last_value.cents(), 2_000);
    }

    #[test]
    fn net_worth_at_both_ends() {
        let s = base()
            .balance(1, date(2023, 12, 31), 10_000)
            .balance(1, date(2024, 6, 1), 30_000)
            .loan(1, &[(1, 10_000)], 120_000, "0", date(2024, 3, 1), 12)
            .build();
        let recap = recap(&s, RecapPeriod::Year(2024), None, today()).unwrap();
        assert_eq!(
            recap.net_worth_start,
            valuation::net_worth_at(&s, date(2023, 12, 31), None)
        );
        assert_eq!(
            recap.net_worth_end,
            valuation::net_worth_at(&s, date(2024, 12, 31), None)
        );
        assert_eq!(recap.net_worth_start.net.cents(), 10_000);
        assert_eq!(
            recap.net_worth_end.loan_debts.cents(),
            20_000,
            "2 installments left"
        );
    }
}
