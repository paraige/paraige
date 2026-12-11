//! Loan calculations: amortization schedule and remaining principal (completed in RUST/16).

use rust_decimal::RoundingStrategy;

use std::collections::BTreeSet;

use crate::dates::{YearMonth, add_days, add_months, months_between};
use crate::ids::{LoanId, LoanPaymentId, TxId};
use crate::model::{Loan, NewLoanPayment};
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money};

/// One installment of the schedule.
#[derive(Debug, Clone, PartialEq)]
pub struct AmortizationRow {
    /// 1 for the first installment.
    pub number: u32,
    pub date: Date,
    pub payment: Money,
    pub principal: Money,
    pub interest: Money,
    /// Principal still owed after this installment.
    pub remaining: Money,
    /// Before the current month.
    pub is_past: bool,
    /// In the current month.
    pub is_current: bool,
}

/// Constant-annuity schedule, exact port of the Kotlin `LoanService.buildAmortization`:
/// - monthly rate `r = annual_rate / 12`, rounded to 10 decimals;
/// - payment `P·r·(1+r)^n / ((1+r)^n − 1)` rounded to the cent (half up), or `P / n` if `r = 0`;
/// - each installment: interest = balance × r (rounded to the cent), principal = payment −
///   interest (at most the balance), balance −= principal.
pub fn amortization(loan: &Loan, today: Date) -> Vec<AmortizationRow> {
    let n = loan.term_months;
    let r = (loan.annual_rate / Decimal::from(12))
        .round_dp_with_strategy(10, RoundingStrategy::MidpointAwayFromZero);
    let payment = monthly_payment(loan.principal.to_decimal(), r, n);
    let first_of_this_month = Date::new(today.year(), today.month(), 1).expect("valid date");

    let mut balance = loan.principal.to_decimal();
    let mut rows = Vec::with_capacity(n as usize);
    for number in 1..=n {
        let date = add_months(loan.start_date, number as i32 - 1);
        let interest = cents(balance * r);
        let principal = (payment - interest).min(balance);
        balance = (balance - principal).max(Decimal::ZERO);
        rows.push(AmortizationRow {
            number,
            date,
            payment: to_money(payment),
            principal: to_money(principal),
            interest: to_money(interest),
            remaining: to_money(balance),
            is_past: date < first_of_this_month,
            is_current: date.year() == today.year() && date.month() == today.month(),
        });
    }
    rows
}

/// Theoretical principal still owed on `date`: zero before the loan starts and once the last
/// installment is paid; otherwise the balance after the installments due so far
/// (k = min(n, whole months since the start + 1)).
pub fn remaining_at(loan: &Loan, date: Date) -> Money {
    if date < loan.start_date || loan.term_months == 0 {
        return Money::ZERO;
    }
    let paid = (months_between(loan.start_date, date) + 1).min(loan.term_months as i32) as usize;
    amortization(loan, date)
        .get(paid - 1)
        .map_or(Money::ZERO, |row| row.remaining)
}

fn monthly_payment(principal: Decimal, r: Decimal, n: u32) -> Decimal {
    if n == 0 {
        return Decimal::ZERO;
    }
    if r.is_zero() {
        return cents(principal / Decimal::from(n));
    }
    // (1+r)^n by successive multiplications, like Java's BigDecimal.pow.
    let one_plus_r = Decimal::ONE + r;
    let mut power = Decimal::ONE;
    for _ in 0..n {
        power *= one_plus_r;
    }
    cents(principal * r * power / (power - Decimal::ONE))
}

/// Rounded to the cent, half away from zero (Java HALF_UP).
fn cents(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

fn to_money(value: Decimal) -> Money {
    Money::try_from_decimal(value).expect("loan amounts fit in Money")
}

/// Monthly installment of the loan (zero without any installment).
pub fn monthly_payment_of(loan: &Loan) -> Money {
    let n = loan.term_months;
    let r = (loan.annual_rate / Decimal::from(12))
        .round_dp_with_strategy(10, RoundingStrategy::MidpointAwayFromZero);
    to_money(monthly_payment(loan.principal.to_decimal(), r, n))
}

/// Start + term in months (the day after the last installment's month, like the Kotlin).
pub fn end_date(loan: &Loan) -> Date {
    add_months(loan.start_date, loan.term_months as i32)
}

/// Date of the last installment.
fn last_installment(loan: &Loan) -> Date {
    add_months(loan.start_date, loan.term_months.max(1) as i32 - 1)
}

/// Everything the loan pages show about one loan.
#[derive(Debug, Clone, PartialEq)]
pub struct LoanDetail {
    pub monthly_payment: Money,
    pub end_date: Date,
    pub schedule: Vec<AmortizationRow>,
    /// Months having at least one recorded payment ("Payé" column).
    pub recorded_months: BTreeSet<YearMonth>,
    /// Installments due so far: clamp(months_between(start, today), 0, n).
    pub paid_months: u32,
    /// Principal still owed today (the whole principal before the start).
    pub remaining: Money,
    pub total_interest: Money,
    /// Principal + total interest.
    pub total_cost: Money,
    /// Principal − remaining.
    pub paid_to_date: Money,
    /// paid_months × 100 / n.
    pub progress_pct: u32,
    pub payments: PaymentsSummary,
}

pub fn loan_detail(s: &Snapshot, loan: &Loan, today: Date) -> LoanDetail {
    let schedule = amortization(loan, today);
    let n = loan.term_months;
    let paid_months = months_between(loan.start_date, today).clamp(0, n as i32) as u32;
    let remaining = if today < loan.start_date {
        loan.principal
    } else {
        remaining_at(loan, today)
    };
    let total_interest: Money = schedule.iter().map(|row| row.interest).sum();
    LoanDetail {
        monthly_payment: monthly_payment_of(loan),
        end_date: end_date(loan),
        recorded_months: s
            .payments_of(loan.id)
            .iter()
            .map(|payment| YearMonth::of(payment.date))
            .collect(),
        paid_months,
        remaining,
        total_interest,
        total_cost: loan.principal + total_interest,
        paid_to_date: loan.principal - remaining,
        progress_pct: (paid_months * 100).checked_div(n).unwrap_or(0),
        payments: payments_summary(s, loan, today),
        schedule,
    }
}

/// The loans of the "Emprunts" page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LoansOverview {
    /// Last installment today or later; the latest end first.
    pub active: Vec<LoanId>,
    /// Every installment is due.
    pub ended: Vec<LoanId>,
    /// Σ principal still owed × the owner's share, in the reference currency.
    pub total_remaining: Money,
    /// Σ installments × share of the running loans, in the reference currency.
    pub total_monthly: Money,
    pub last_end_date: Option<Date>,
}

/// Loans the owner holds a share of (all loans without owner filter).
pub fn loans_overview(s: &Snapshot, owner: Option<Holder>, today: Date) -> LoansOverview {
    let mut overview = LoansOverview::default();
    let mut active: Vec<&Loan> = Vec::new();
    for loan in &s.loans {
        let Some(share) = s.share_for(&loan.owners, owner) else {
            continue;
        };
        if last_installment(loan) < today {
            overview.ended.push(loan.id);
            continue;
        }
        // Totals in the reference currency (a loan without rate adds nothing: alert).
        let convert = |amount: Money| {
            s.convert(amount, &loan.currency, today)
                .unwrap_or(Money::ZERO)
        };
        overview.total_remaining += convert(share.apply(remaining_at(loan, today)));
        overview.total_monthly += convert(share.apply(monthly_payment_of(loan)));
        overview.last_end_date = overview.last_end_date.max(Some(end_date(loan)));
        active.push(loan);
    }
    active.sort_by_key(|loan| std::cmp::Reverse(end_date(loan)));
    overview.active = active.into_iter().map(|loan| loan.id).collect();
    overview
}

/// Recorded payments compared with the schedule.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PaymentsSummary {
    pub count: usize,
    pub total_recorded: Money,
    /// Σ installments dated today or before.
    pub expected_to_date: Money,
    /// total_recorded − expected_to_date (> 0: ahead, < 0: behind).
    pub difference: Money,
    pub last_payment_date: Option<Date>,
    /// Months of installments due so far without any payment.
    pub missing_months: Vec<YearMonth>,
}

pub fn payments_summary(s: &Snapshot, loan: &Loan, today: Date) -> PaymentsSummary {
    let payments = s.payments_of(loan.id);
    let recorded: BTreeSet<YearMonth> = payments
        .iter()
        .map(|payment| YearMonth::of(payment.date))
        .collect();
    let due: Vec<AmortizationRow> = amortization(loan, today)
        .into_iter()
        .filter(|row| row.date <= today)
        .collect();
    let total_recorded: Money = payments.iter().map(|payment| payment.amount).sum();
    let expected_to_date: Money = due.iter().map(|row| row.payment).sum();
    PaymentsSummary {
        count: payments.len(),
        total_recorded,
        expected_to_date,
        difference: total_recorded - expected_to_date,
        last_payment_date: payments.iter().map(|payment| payment.date).max(),
        missing_months: due
            .iter()
            .map(|row| YearMonth::of(row.date))
            .filter(|month| !recorded.contains(month))
            .collect(),
    }
}

/// Debits that look like installments of the loan: on its linked account, |amount| within
/// ±2 % of the monthly payment, from 5 days before the start to min(today, end + 1 month), not
/// linked to a payment of any loan yet. Oldest first.
pub fn payment_candidates(s: &Snapshot, loan: &Loan, today: Date) -> Vec<TxId> {
    let Some(account_id) = loan.linked_account_id else {
        return Vec::new();
    };
    let monthly = monthly_payment_of(loan).cents();
    let tolerance = monthly * 2 / 100;
    let linked: BTreeSet<TxId> = s
        .loan_payments
        .iter()
        .filter_map(|payment| payment.tx_id)
        .collect();
    let from = add_days(loan.start_date, -5);
    let to = today.min(add_months(end_date(loan), 1));
    s.txs
        .range(from, add_days(to, 1))
        .iter()
        .filter(|tx| tx.account_id == account_id && tx.amount.is_negative())
        .filter(|tx| (tx.amount.cents().abs() - monthly).abs() <= tolerance)
        .filter(|tx| !linked.contains(&tx.id))
        .map(|tx| tx.id)
        .collect()
}

/// Largest gap, in days, between a payment and the debit it is linked to automatically (an
/// installment due on the 15th may be debited on the 4th).
pub const LINK_MAX_DAYS: i64 = 20;

/// Recorded payments not linked to a transaction yet, each matched with a debit of the loan's
/// linked account: amount within ±2 % of the payment, at most 20 days apart, not linked to any
/// payment. Each debit is used once; the closest dates are matched first. Sorted by payment
/// date.
pub fn link_suggestions(s: &Snapshot, loan: &Loan) -> Vec<(LoanPaymentId, TxId)> {
    let Some(account_id) = loan.linked_account_id else {
        return Vec::new();
    };
    let linked: BTreeSet<TxId> = s
        .loan_payments
        .iter()
        .filter_map(|payment| payment.tx_id)
        .collect();
    let mut pairs: Vec<(i64, crate::Date, LoanPaymentId, TxId)> = Vec::new();
    for payment in s.payments_of(loan.id).iter().filter(|p| p.tx_id.is_none()) {
        let tolerance = payment.amount.cents() * 2 / 100;
        let from = add_days(payment.date, -LINK_MAX_DAYS);
        let to = add_days(payment.date, LINK_MAX_DAYS + 1);
        for tx in s.txs.range(from, to) {
            let matches = tx.account_id == account_id
                && tx.amount.is_negative()
                && (tx.amount.cents().abs() - payment.amount.cents()).abs() <= tolerance
                && !linked.contains(&tx.id);
            if matches {
                let gap = (tx.booking_date - payment.date).get_days().abs() as i64;
                pairs.push((gap, payment.date, payment.id, tx.id));
            }
        }
    }
    pairs.sort();
    let mut used_payments = BTreeSet::new();
    let mut used_txs = BTreeSet::new();
    let mut chosen: Vec<(crate::Date, LoanPaymentId, TxId)> = Vec::new();
    for (_, date, payment, tx) in pairs {
        if used_payments.contains(&payment) || used_txs.contains(&tx) {
            continue;
        }
        used_payments.insert(payment);
        used_txs.insert(tx);
        chosen.push((date, payment, tx));
    }
    chosen.sort();
    chosen
        .into_iter()
        .map(|(_, payment, tx)| (payment, tx))
        .collect()
}

/// Payments for "record the missing past installments": one per missing month, on the
/// installment's date and for its amount, with `note`.
pub fn missing_installments(
    s: &Snapshot,
    loan: &Loan,
    today: Date,
    note: &str,
) -> Vec<NewLoanPayment> {
    let missing: BTreeSet<YearMonth> = payments_summary(s, loan, today)
        .missing_months
        .into_iter()
        .collect();
    amortization(loan, today)
        .into_iter()
        .filter(|row| row.date <= today && missing.contains(&YearMonth::of(row.date)))
        .map(|row| NewLoanPayment {
            loan_id: loan.id,
            date: row.date,
            amount: row.payment,
            tx_id: None,
            note: Some(note.to_string()),
        })
        .collect()
}

/// Error key if the payment cannot be saved: amount not positive, same (date, amount) as
/// another payment of the loan, or transaction already linked to another payment.
/// `editing`: the payment being changed (not a duplicate of itself).
pub fn validate_payment(
    s: &Snapshot,
    payment: &NewLoanPayment,
    editing: Option<LoanPaymentId>,
) -> Option<&'static str> {
    if !payment.amount.is_positive() {
        return Some("loans.error.amount");
    }
    let others = || {
        s.loan_payments
            .iter()
            .filter(move |other| Some(other.id) != editing)
    };
    if others().any(|other| {
        other.loan_id == payment.loan_id
            && other.date == payment.date
            && other.amount == payment.amount
    }) {
        return Some("loans.error.duplicate");
    }
    if payment.tx_id.is_some() && others().any(|other| other.tx_id == payment.tx_id) {
        return Some("loans.error.tx_linked");
    }
    None
}

#[cfg(test)]
mod link_tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, LoanPayment};
    use crate::test_support::SnapshotBuilder;

    fn payment(id: LoanPaymentId, day: Date, cents: i64) -> LoanPayment {
        LoanPayment {
            id,
            loan_id: 1,
            date: day,
            amount: Money::from_cents(cents),
            tx_id: None,
            note: None,
            created_at: crate::Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn unlinked_payments_find_their_debit() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(6, 1, AccountType::Checking)
            .account(7, 1, AccountType::Checking)
            .loan(1, &[(1, 10_000)], 28_500_000, "1.5", date(2019, 8, 15), 240)
            .loan_linked(1, 6)
            .tx_desc(6, date(2025, 1, 4), -131_070, None, "PRET") // id 1: payment of Jan 15th
            .tx_desc(6, date(2025, 2, 4), -131_070, None, "PRET") // 2: Feb 15th
            .tx_desc(7, date(2025, 3, 4), -131_070, None, "PRET") // 3: other account
            .tx_desc(6, date(2025, 3, 4), -50_000, None, "AUTRE") // 4: other amount
            .tx_desc(6, date(2024, 11, 1), -131_070, None, "PRET") // 5: 44 days before
            .loan_payments(vec![
                payment(10, date(2024, 12, 15), 131_070),
                payment(11, date(2025, 1, 15), 131_070),
                payment(12, date(2025, 2, 15), 131_070),
                payment(13, date(2025, 3, 15), 131_070),
            ])
            .build();
        let loan = &s.loans[0];
        // Dec 15th: Jan 4th is 20 days away, but closer to Jan 15th: used there.
        assert_eq!(link_suggestions(&s, loan), [(11, 1), (12, 2)]);
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;
    use crate::Timestamp;
    use crate::ownership::sole_owner;

    fn loan(principal_cents: i64, rate: &str, start: Date, term_months: u32) -> Loan {
        Loan {
            id: 1,
            owners: sole_owner(1),
            linked_account_id: None,
            lender_bank_id: None,
            name: "Loan".to_string(),
            principal: Money::from_cents(principal_cents),
            currency: "EUR".to_string(),
            annual_rate: Decimal::from_str(rate).unwrap(),
            start_date: start,
            term_months,
            created_at: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn schedule_matches_the_kotlin_values() {
        let schedule = amortization(
            &loan(10_000_000, "0.035", date(2024, 1, 15), 240),
            date(2024, 3, 1),
        );
        assert_eq!(schedule.len(), 240);
        assert_eq!(schedule[0].payment, Money::from_cents(57_996));
        assert_eq!(schedule[0].interest, Money::from_cents(29_167));
        assert_eq!(schedule[0].principal, Money::from_cents(28_829));
        assert_eq!(schedule[0].remaining, Money::from_cents(9_971_171));
        let total_interest: Money = schedule.iter().map(|row| row.interest).sum();
        assert_eq!(total_interest, Money::from_cents(3_919_029));
        let last = schedule.last().unwrap();
        assert_eq!(last.remaining, Money::ZERO);
        assert_eq!(last.principal, Money::from_cents(57_816));
        assert_eq!(last.interest, Money::from_cents(169));
        assert_eq!(last.date, date(2043, 12, 15));
        assert!(schedule[0].is_past && schedule[1].is_past && schedule[2].is_current);
    }

    #[test]
    fn zero_rate_splits_the_principal() {
        let schedule = amortization(
            &loan(1_200_000, "0", date(2024, 1, 1), 24),
            date(2024, 1, 1),
        );
        assert!(
            schedule
                .iter()
                .all(|row| row.payment == Money::from_cents(50_000))
        );
        assert_eq!(schedule[23].remaining, Money::ZERO);
    }

    #[test]
    fn remaining_principal_over_time() {
        let loan = loan(10_000_000, "0.035", date(2024, 1, 15), 240);
        let schedule = amortization(&loan, date(2024, 1, 15));
        assert_eq!(
            remaining_at(&loan, date(2024, 1, 14)),
            Money::ZERO,
            "not started"
        );
        assert_eq!(
            remaining_at(&loan, date(2024, 1, 15)),
            schedule[0].remaining
        );
        assert_eq!(
            remaining_at(&loan, date(2024, 3, 10)),
            schedule[1].remaining
        );
        assert_eq!(
            remaining_at(&loan, date(2044, 1, 1)),
            Money::ZERO,
            "fully repaid"
        );
    }

    mod tracking {
        use jiff::civil::date;

        use super::super::*;
        use crate::model::AccountType;
        use crate::test_support::SnapshotBuilder;

        /// 100 000 € at 3.5 % over 240 months: installments of 579,96 €.
        fn base() -> SnapshotBuilder {
            SnapshotBuilder::new()
                .owner(1, "Alex")
                .owner(2, "Eva")
                .account(1, 1, AccountType::Checking)
                .account(2, 1, AccountType::Checking)
                .loan(
                    1,
                    &[(1, 5000), (2, 5000)],
                    10_000_000,
                    "0.035",
                    date(2024, 1, 15),
                    240,
                )
        }

        #[test]
        fn detail_progress_and_costs() {
            let s = base().loan_payment(1, date(2024, 2, 20), 57_996).build();
            let loan = &s.loans[0];
            let detail = loan_detail(&s, loan, date(2024, 3, 10));
            assert_eq!(detail.monthly_payment.cents(), 57_996);
            assert_eq!(detail.paid_months, 1);
            assert_eq!(detail.remaining, detail.schedule[1].remaining);
            assert_eq!(detail.progress_pct, 0, "1 × 100 / 240");
            assert_eq!(detail.total_cost, loan.principal + detail.total_interest);
            assert!(detail.recorded_months.contains(&YearMonth::new(2024, 2)));
            assert_eq!(detail.end_date, date(2044, 1, 15));

            let before = loan_detail(&s, loan, date(2023, 12, 1));
            assert_eq!((before.paid_months, before.remaining), (0, loan.principal));
            assert_eq!(before.paid_to_date, Money::ZERO);
            let after = loan_detail(&s, loan, date(2050, 1, 1));
            assert_eq!((after.paid_months, after.remaining), (240, Money::ZERO));
            assert_eq!(after.progress_pct, 100);
        }

        #[test]
        fn overview_totals_owner_filter_and_ended_loans() {
            let s = base()
                .loan(2, &[(1, 10_000)], 120_000, "0", date(2020, 1, 1), 12)
                .loan(3, &[(1, 10_000)], 120_000, "0", date(2024, 1, 1), 60)
                .build();
            let today = date(2024, 6, 1);
            let all = loans_overview(&s, None, today);
            assert_eq!(all.ended, [2]);
            assert_eq!(all.active, [1, 3], "latest end first");
            assert_eq!(all.total_monthly.cents(), 57_996 + 2_000);
            let eva = loans_overview(&s, Some(Holder::Owner(2)), today);
            assert_eq!(eva.active, [1]);
            assert_eq!(eva.total_monthly.cents(), 28_998, "half of the shared loan");
            assert_eq!(
                eva.total_remaining,
                Share::from_basis_points(5000)
                    .unwrap()
                    .apply(remaining_at(&s.loans[0], today))
            );
            assert_eq!(all.last_end_date, Some(date(2044, 1, 15)));
        }

        #[test]
        fn payments_summary_compares_with_the_schedule() {
            let s = base()
                .loan_payment(1, date(2024, 1, 15), 57_996)
                .loan_payment(1, date(2024, 3, 2), 57_996) // March, other day: not missing
                .build();
            let summary = payments_summary(&s, &s.loans[0], date(2024, 3, 20));
            assert_eq!(summary.count, 2);
            assert_eq!(summary.expected_to_date.cents(), 3 * 57_996);
            assert_eq!(
                summary.difference.cents(),
                -57_996,
                "one installment behind"
            );
            assert_eq!(summary.missing_months, [YearMonth::new(2024, 2)]);
            assert_eq!(summary.last_payment_date, Some(date(2024, 3, 2)));

            let ahead = base().loan_payment(1, date(2024, 1, 15), 200_000).build();
            let summary = payments_summary(&ahead, &ahead.loans[0], date(2024, 1, 20));
            assert!(summary.difference.is_positive());

            let missing = missing_installments(&s, &s.loans[0], date(2024, 3, 20), "Échéance");
            assert_eq!(missing.len(), 1);
            assert_eq!(
                (missing[0].date, missing[0].amount.cents()),
                (date(2024, 2, 15), 57_996)
            );
            assert_eq!(missing[0].note.as_deref(), Some("Échéance"));
        }

        #[test]
        fn candidates_are_the_matching_debits_of_the_linked_account() {
            let s = base()
                .tx(1, date(2024, 1, 15), -57_996, None) // exact
                .tx(1, date(2024, 2, 15), -58_900, None) // +1.6 %: within 2 %
                .tx(1, date(2024, 3, 15), -60_000, None) // +3.5 %: refused
                .tx(2, date(2024, 3, 15), -57_996, None) // other account
                .tx(1, date(2024, 4, 15), 57_996, None) // credit
                .tx(1, date(2023, 12, 1), -57_996, None) // long before the start
                .tx(1, date(2024, 5, 15), -57_996, None) // after today
                .tx(1, date(2024, 1, 20), -57_996, None)
                .loan_payment_of_last_tx(1) // already linked
                .loan_linked(1, 1)
                .build();
            let mut unlinked = s.loans[0].clone();
            unlinked.linked_account_id = None;
            assert!(payment_candidates(&s, &unlinked, date(2024, 4, 30)).is_empty());
            let candidates = payment_candidates(&s, &s.loans[0], date(2024, 4, 30));
            let dates: Vec<Date> = candidates
                .iter()
                .map(|id| s.txs.get(*id).unwrap().booking_date)
                .collect();
            assert_eq!(dates, [date(2024, 1, 15), date(2024, 2, 15)]);
        }

        #[test]
        fn payments_are_validated() {
            let s = base()
                .tx(1, date(2024, 1, 15), -57_996, None)
                .loan_payment_of_last_tx(1)
                .build();
            let existing = s.loan_payments[0].clone();
            let payment = |cents: i64, tx_id: Option<TxId>| NewLoanPayment {
                loan_id: 1,
                date: date(2024, 1, 15),
                amount: Money::from_cents(cents),
                tx_id,
                note: None,
            };
            assert_eq!(
                validate_payment(&s, &payment(0, None), None),
                Some("loans.error.amount")
            );
            assert_eq!(
                validate_payment(&s, &payment(57_996, None), None),
                Some("loans.error.duplicate")
            );
            assert_eq!(
                validate_payment(&s, &payment(57_996, existing.tx_id), Some(existing.id)),
                None,
                "editing itself"
            );
            assert_eq!(
                validate_payment(&s, &payment(1_000, existing.tx_id), None),
                Some("loans.error.tx_linked")
            );
            assert_eq!(validate_payment(&s, &payment(1_000, None), None), None);
        }

        use crate::ownership::Share;
    }
}
