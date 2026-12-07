//! Projection (RUST/26-prevision.md, 26a): "and in X years?". Month by month, in today's euros,
//! for three return hypotheses: investments and goods grow at their class's real rate, cash at
//! its account's rate minus inflation, the measured savings are added, loans follow their
//! schedule. No randomness: one path per hypothesis.

use std::collections::BTreeMap;

use crate::analytics::recap::in_out_between;
use crate::analytics::{loans, valuation};
use crate::dates::{YearMonth, add_days, add_months};
use crate::ids::OwnerId;
use crate::model::AssetType;
use crate::ownership;
use crate::snapshot::Snapshot;
use crate::{Date, Money};

/// Return hypothesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Hypothesis {
    Prudent,
    Central,
    Favorable,
}

impl Hypothesis {
    pub const ALL: [Hypothesis; 3] = [
        Hypothesis::Prudent,
        Hypothesis::Central,
        Hypothesis::Favorable,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            Hypothesis::Prudent => "projection.prudent",
            Hypothesis::Central => "projection.central",
            Hypothesis::Favorable => "projection.favorable",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Where a class of assets goes: investments (available capital) or goods (not liquid).
fn is_investment(asset_type: AssetType) -> bool {
    matches!(
        asset_type,
        AssetType::Etf | AssetType::Stock | AssetType::Crypto | AssetType::Gold | AssetType::Silver
    )
}

/// Real yearly return of a class, for each hypothesis (prudent, central, favorable).
pub fn class_rates(asset_type: AssetType) -> [f64; 3] {
    match asset_type {
        AssetType::Etf => [0.015, 0.045, 0.065],
        AssetType::Stock => [0.01, 0.045, 0.07],
        AssetType::Crypto => [0.0, 0.05, 0.12],
        AssetType::Gold => [-0.01, 0.01, 0.03],
        AssetType::Silver => [-0.02, 0.005, 0.03],
        AssetType::House => [0.0, 0.01, 0.02],
        AssetType::Car => [-0.15, -0.15, -0.15],
        AssetType::Watch => [-0.02, 0.0, 0.02],
    }
}

/// What the user may set; `None` means "measured in the data".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectionParams {
    pub owner: Option<OwnerId>,
    pub years: u32,
    /// Monthly savings in today's euros (instead of the measured ones).
    pub monthly_savings: Option<Money>,
    /// Share of the savings that goes to investments, 0..=1 (instead of today's share).
    pub invested_share: Option<f64>,
    /// Yearly inflation, as a fraction (0.02).
    pub inflation: f64,
}

/// A loan still running: its end, its installment (owner's share, nominal).
#[derive(Debug, Clone, PartialEq)]
pub struct LoanEnd {
    pub name: String,
    pub end: Date,
    pub installment: Money,
}

/// What the projection starts from, with the source of each value (to show it).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionInputs {
    pub start: Date,
    /// Investments and goods today, by class.
    pub investments: BTreeMap<AssetType, f64>,
    pub goods: BTreeMap<AssetType, f64>,
    pub cash: f64,
    /// Weighted real rate of the cash (account rates − inflation).
    pub cash_rate: f64,
    pub debts: f64,
    /// Measured over these months (inclusive): what accumulated on the accounts each month.
    pub measured_from: Date,
    pub measured_to: Date,
    pub measured_savings: Money,
    /// Months of the measured period with at least one transaction, and its income: with
    /// fewer than 3 months or no income, the measured savings mean little (new database).
    pub measured_months_with_data: u32,
    pub measured_income: Money,
    pub monthly_savings: Money,
    pub savings_measured: bool,
    pub invested_share: f64,
    pub share_measured: bool,
    pub loans: Vec<LoanEnd>,
}

impl ProjectionInputs {
    /// The savings are measured (not typed) over too little: fewer than 3 months of
    /// transactions, or no income at all (salary not imported or not categorized).
    pub fn thin_history(&self) -> bool {
        self.savings_measured
            && (self.measured_months_with_data < 3 || !self.measured_income.is_positive())
    }
}

/// One month of a path, in today's euros.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProjectionPoint {
    pub date: Date,
    pub investments: f64,
    pub cash: f64,
    pub goods: f64,
    pub debts: f64,
}

impl ProjectionPoint {
    pub fn net(&self) -> f64 {
        self.investments + self.cash + self.goods - self.debts
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    pub inputs: ProjectionInputs,
    /// One path per hypothesis (index: `Hypothesis as usize`), a point per month from today.
    pub paths: [Vec<ProjectionPoint>; 3],
}

impl Projection {
    pub fn path(&self, hypothesis: Hypothesis) -> &[ProjectionPoint] {
        &self.paths[hypothesis.index()]
    }

    /// First month when the net worth reaches `target` (`None`: not within the horizon).
    pub fn reached(&self, hypothesis: Hypothesis, target: f64) -> Option<Date> {
        self.path(hypothesis)
            .iter()
            .find(|point| point.net() >= target)
            .map(|point| point.date)
    }

    /// The point `years` years from today.
    pub fn at_years(&self, hypothesis: Hypothesis, years: u32) -> Option<&ProjectionPoint> {
        self.path(hypothesis).get(years as usize * 12)
    }
}

fn euros(money: Money) -> f64 {
    money.cents() as f64 / 100.0
}

fn monthly(rate: f64) -> f64 {
    (1.0 + rate).powf(1.0 / 12.0) - 1.0
}

/// What today's data says: compartments, cash rate, debts, measured savings, loans running.
pub fn inputs(s: &Snapshot, params: &ProjectionParams, today: Date) -> ProjectionInputs {
    let owner = params.owner;
    let mut investments = BTreeMap::new();
    let mut goods = BTreeMap::new();
    for position in valuation::positions_at(s, today, owner) {
        let target = if is_investment(position.asset_type) {
            &mut investments
        } else {
            &mut goods
        };
        *target.entry(position.asset_type).or_insert(0.0) += euros(position.value);
    }
    let mut cash = 0.0;
    let (mut weighted, mut positive) = (0.0, 0.0);
    // An account holding assets adds nothing: its assets are in the compartments above.
    for value in valuation::account_values_at(s, today, owner, None) {
        let amount = euros(value.counted());
        cash += amount;
        if amount > 0.0 {
            let rate = s.account(value.account_id).map_or(0.0, |account| {
                account.interest_rate.try_into().unwrap_or(0.0)
            });
            weighted += amount * rate;
            positive += amount;
        }
    }
    let account_rate = if positive > 0.0 {
        weighted / positive
    } else {
        0.0
    };
    let debts = valuation::loan_debts_at(s, today, owner)
        .iter()
        .map(|(_, remaining)| euros(*remaining))
        .sum();

    // The last 12 complete months.
    let this_month = YearMonth::of(today);
    let measured_to = this_month.first_day().yesterday().unwrap_or(today);
    let measured_from = add_months(this_month.first_day(), -12);
    let in_out = in_out_between(s, measured_from, measured_to, owner);
    // What accumulated on the accounts: the principal repaid left them too.
    let accumulated = in_out.savings - in_out.loan_principal;
    let measured_savings = Money::from_cents(accumulated.cents() / i64::from(in_out.months));
    let measured_months_with_data = s
        .txs
        .range(measured_from, add_days(measured_to, 1))
        .iter()
        .filter(|tx| s.account_share(tx.account_id, owner).is_some())
        .map(|tx| YearMonth::of(tx.booking_date))
        .collect::<std::collections::BTreeSet<_>>()
        .len() as u32;

    let loans: Vec<LoanEnd> = s
        .loans
        .iter()
        .filter_map(|loan| {
            let share = ownership::share_for(&loan.owners, owner)?;
            let end = loans::end_date(loan);
            let installment = share.apply(loans::monthly_payment_of(loan));
            let installment = s.convert(installment, &loan.currency, today)?;
            (end > today).then(|| LoanEnd {
                name: loan.name.clone(),
                end,
                installment,
            })
        })
        .collect();

    let invested: f64 = investments.values().sum();
    let measured_share = if invested + cash.max(0.0) > 0.0 {
        (invested / (invested + cash.max(0.0)) * 10.0).round() / 10.0
    } else {
        0.5
    };
    ProjectionInputs {
        start: today,
        investments,
        goods,
        cash,
        cash_rate: account_rate - params.inflation,
        debts,
        measured_from,
        measured_to,
        measured_savings,
        measured_months_with_data,
        measured_income: in_out.income,
        monthly_savings: params.monthly_savings.unwrap_or(measured_savings),
        savings_measured: params.monthly_savings.is_none(),
        invested_share: params
            .invested_share
            .unwrap_or(measured_share)
            .clamp(0.0, 1.0),
        share_measured: params.invested_share.is_none(),
        loans,
    }
}

/// The three paths, month by month over `params.years`.
pub fn projection(s: &Snapshot, params: &ProjectionParams, today: Date) -> Projection {
    let inputs = inputs(s, params, today);
    let owner = params.owner;
    let months = params.years as usize * 12;
    let monthly_inflation = monthly(params.inflation);
    // Surplus without the loans (assumed constant in today's euros): the installments still
    // due are taken from it each month, so an installment that ends becomes savings.
    let running: f64 = inputs
        .loans
        .iter()
        .map(|loan| euros(loan.installment))
        .sum();
    let surplus = euros(inputs.monthly_savings) + running;
    // Remaining principal of each loan, month by month (nominal, owner's share).
    let debt_at = |date: Date| -> f64 {
        s.loans
            .iter()
            .filter_map(|loan| {
                let share = ownership::share_for(&loan.owners, owner)?;
                // At today's rate: the projection is in today's money.
                let remaining = share.apply(loans::remaining_at(loan, date));
                Some(euros(s.convert(remaining, &loan.currency, today)?))
            })
            .sum()
    };
    let installments_at = |date: Date| -> f64 {
        inputs
            .loans
            .iter()
            // `end` is the month after the last installment.
            .filter(|loan| date < loan.end)
            .map(|loan| euros(loan.installment))
            .sum()
    };
    let invested_total: f64 = inputs.investments.values().sum();

    let paths = Hypothesis::ALL.map(|hypothesis| {
        let index = hypothesis.index();
        let mut investments = inputs.investments.clone();
        let mut goods = inputs.goods.clone();
        let mut cash = inputs.cash;
        let mut points = Vec::with_capacity(months + 1);
        points.push(ProjectionPoint {
            date: today,
            investments: invested_total,
            cash,
            goods: goods.values().sum(),
            debts: inputs.debts,
        });
        let mut deflator = 1.0;
        for month in 1..=months {
            let date = add_months(today, month as i32);
            deflator *= 1.0 + monthly_inflation;
            for (asset_type, value) in investments.iter_mut().chain(goods.iter_mut()) {
                *value *= 1.0 + monthly(class_rates(*asset_type)[index]);
            }
            cash *= 1.0 + monthly(inputs.cash_rate);
            let contribution = surplus - installments_at(date) / deflator;
            if contribution > 0.0 {
                let invested = contribution * inputs.invested_share;
                add_invested(&mut investments, invested);
                cash += contribution - invested;
            } else {
                cash += contribution;
            }
            points.push(ProjectionPoint {
                date,
                investments: investments.values().sum(),
                cash,
                goods: goods.values().sum(),
                debts: debt_at(date) / deflator,
            });
        }
        points
    });
    Projection { inputs, paths }
}

/// Spreads `amount` over the classes held, in proportion (ETF when none is held).
fn add_invested(investments: &mut BTreeMap<AssetType, f64>, amount: f64) {
    let total: f64 = investments.values().filter(|value| **value > 0.0).sum();
    if total <= 0.0 {
        *investments.entry(AssetType::Etf).or_insert(0.0) += amount;
        return;
    }
    for value in investments.values_mut().filter(|value| **value > 0.0) {
        *value += amount * *value / total;
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    fn params(years: u32) -> ProjectionParams {
        ProjectionParams {
            owner: None,
            years,
            monthly_savings: None,
            invested_share: None,
            inflation: 0.0,
        }
    }

    #[test]
    fn nothing_moves_without_savings_nor_returns() {
        // Only cash at 0 %, no transaction: flat.
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2026, 11, 30), 1_000_000)
            .build();
        let p = projection(&s, &params(5), date(2026, 12, 2));
        let last = p.at_years(Hypothesis::Central, 5).unwrap();
        assert!((last.net() - 10_000.0).abs() < 0.01, "{}", last.net());
        assert_eq!(p.path(Hypothesis::Central).len(), 61);
    }

    #[test]
    fn compound_interest_matches_the_closed_formula() {
        // 50 000 € of ETF at 4.5 % and 500 € a month, all invested, for 10 years.
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "World")
            .trade(1, 1, date(2025, 1, 2), TradeSide::Buy, "500", "100")
            .price(1, date(2026, 12, 1), "100")
            .build();
        let mut p = params(10);
        p.monthly_savings = Some(Money::from_cents(50_000));
        p.invested_share = Some(1.0);
        let result = projection(&s, &p, date(2026, 12, 2));
        let r: f64 = monthly(0.045);
        let expected = 50_000.0 * 1.045_f64.powi(10) + 500.0 * ((1.0 + r).powi(120) - 1.0) / r;
        let net = result.at_years(Hypothesis::Central, 10).unwrap().net();
        assert!((net - expected).abs() < 1.0, "{net} vs {expected}");
        assert!((expected - 153_000.0).abs() < 1_500.0);
        // Prudent < central < favorable.
        let at = |h| result.at_years(h, 10).unwrap().net();
        assert!(at(Hypothesis::Prudent) < net && net < at(Hypothesis::Favorable));
        assert_eq!(
            result
                .reached(Hypothesis::Central, 100_000.0)
                .map(YearMonth::of),
            result
                .path(Hypothesis::Central)
                .iter()
                .find(|point| point.net() >= 100_000.0)
                .map(|point| YearMonth::of(point.date))
        );
        assert_eq!(result.reached(Hypothesis::Central, 10_000_000.0), None);
    }

    #[test]
    fn a_loan_ends_and_its_installment_becomes_savings() {
        // 12 000 € over 12 months at 0 %: 1 000 € a month, from 2026-11-02 (2 installments
        // paid by 2026-12-02), last one on 2027-10-02.
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2026, 11, 30), 0)
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2026, 11, 2), 12)
            .build();
        let mut p = params(2);
        p.monthly_savings = Some(Money::ZERO);
        p.invested_share = Some(0.0);
        let result = projection(&s, &p, date(2026, 12, 2));
        let path = result.path(Hypothesis::Central);
        assert!((path[0].debts - 10_000.0).abs() < 0.01, "{}", path[0].debts);
        assert!(path[10].debts.abs() < 0.01, "{}", path[10].debts);
        // The measured savings are what is left after the installments: while the loan runs,
        // the cash does not move and the net worth grows by the principal repaid. Then the
        // freed installment is saved: +1 000 € a month.
        assert!(path[10].cash.abs() < 0.01, "{}", path[10].cash);
        assert!((path[10].net() - path[0].net() - 10_000.0).abs() < 1.0);
        assert!((path[22].net() - path[10].net() - 12_000.0).abs() < 1.0);
    }

    #[test]
    fn measured_savings_follow_the_recap() {
        // Last 12 complete months: 2 000 € of salary and 1 500 € of spending each month.
        let mut builder = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(1, "Salaire")
            .category_flags(1, false, true, false)
            .category(2, "Courses");
        for month in 0..12 {
            let day = add_months(date(2025, 12, 5), month);
            builder = builder
                .tx_desc(1, day, 200_000, Some(1), "SALAIRE")
                .tx_desc(1, day, -150_000, Some(2), "COURSES");
        }
        let s = builder.build();
        let inputs = inputs(&s, &params(10), date(2026, 12, 2));
        assert_eq!(inputs.measured_from, date(2025, 12, 1));
        assert_eq!(inputs.measured_to, date(2026, 11, 30));
        assert_eq!(inputs.measured_savings, Money::from_cents(50_000));
        assert!(inputs.savings_measured);
        assert_eq!(inputs.measured_months_with_data, 12);
        assert!(!inputs.thin_history());
    }

    #[test]
    fn little_data_is_flagged() {
        // One month of card spending, no income: the measured savings mean little.
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Card)
            .category(2, "Courses")
            .tx_desc(1, date(2026, 11, 5), -150_000, Some(2), "COURSES")
            .build();
        let measured = inputs(&s, &params(10), date(2026, 12, 2));
        assert_eq!(measured.measured_months_with_data, 1);
        assert!(measured.thin_history());
        // Savings typed by hand: nothing measured, nothing to flag.
        let typed = ProjectionParams {
            monthly_savings: Some(Money::from_cents(50_000)),
            ..params(10)
        };
        assert!(!inputs(&s, &typed, date(2026, 12, 2)).thin_history());
    }
}
