//! Pure conversion rules from the Kotlin data (unit-tested).

use std::str::FromStr;

use anyhow::Context as _;
use paraige_core::text::search_key;
use paraige_core::{Date, Decimal, Money};

/// Name of the Kotlin "uncategorized" category: its transactions become `category_id = NULL`.
pub const UNCATEGORIZED: &str = "Non catégorisé";

pub fn is_uncategorized(name: &str) -> bool {
    search_key(name) == search_key(UNCATEGORIZED)
}

/// "Boursobank/BOURSOBANK_ACCOUNT_V1" -> "BOURSOBANK_ACCOUNT_V1" (the Kotlin app stored
/// "bank/format"); without '/', the whole string.
pub fn format_id_from_source(source_name: &str) -> &str {
    source_name
        .split_once('/')
        .map_or(source_name, |(_, format_id)| format_id)
}

/// Category flags, which replace the names hard-coded in the Kotlin app:
/// (fixed_charge, income, transfer). Case and accents are ignored.
pub fn category_flags(name: &str) -> (bool, bool, bool) {
    const FIXED_CHARGES: [&str; 11] = [
        "abonnement",
        "assurances",
        "banque",
        "energie",
        "impots",
        "logement",
        "pret",
        "travail",
        "ecole",
        "investissement",
        "sport",
    ];
    let key = search_key(name);
    (
        FIXED_CHARGES.contains(&key.as_str()),
        key == "traitement",
        key == "virement",
    )
}

/// Parses a PostgreSQL numeric ("-12.50") into cents. Returns whether it had to be rounded
/// (more than 2 decimals).
pub fn cents(text: &str) -> anyhow::Result<(Money, bool)> {
    let value = Decimal::from_str(text).with_context(|| format!("invalid amount {text:?}"))?;
    let money = Money::try_from_decimal(value)?;
    Ok((money, value.normalize().scale() > 2))
}

/// A decimal as stored in SQLite: trailing zeros removed ("0.0550" -> "0.055").
pub fn decimal_text(text: &str) -> anyhow::Result<String> {
    let value = Decimal::from_str(text).with_context(|| format!("invalid number {text:?}"))?;
    Ok(value.normalize().to_string())
}

/// A run of identical balances: first and last date, number of points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdenticalRun {
    pub from: Date,
    pub to: Date,
    pub points: usize,
}

/// Runs of at least `min_points` consecutive balance points (sorted by date) with the same
/// amount: a sign of the Kotlin Boursobank import bug (RUST/21).
pub fn identical_runs(points: &[(Date, i64)], min_points: usize) -> Vec<IdenticalRun> {
    let mut runs = Vec::new();
    let mut start = 0;
    for end in 1..=points.len() {
        let run_continues = end < points.len() && points[end].1 == points[start].1;
        if run_continues {
            continue;
        }
        let length = end - start;
        if length >= min_points {
            runs.push(IdenticalRun {
                from: points[start].0,
                to: points[end - 1].0,
                points: length,
            });
        }
        start = end;
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(n: i8) -> Date {
        Date::new(2025, 1, n).unwrap()
    }

    #[test]
    fn format_id_is_the_part_after_the_bank() {
        assert_eq!(
            format_id_from_source("Boursobank/BOURSOBANK_ACCOUNT_V1"),
            "BOURSOBANK_ACCOUNT_V1"
        );
        assert_eq!(
            format_id_from_source("Crédit Mutuel/CREDIT_MUTUEL_V1"),
            "CREDIT_MUTUEL_V1"
        );
        assert_eq!(format_id_from_source("REVOLUT_V1"), "REVOLUT_V1");
    }

    #[test]
    fn category_flags_ignore_case_and_accents() {
        assert_eq!(category_flags("Énergie"), (true, false, false));
        assert_eq!(category_flags("energie"), (true, false, false));
        assert_eq!(category_flags("Prêt"), (true, false, false));
        assert_eq!(category_flags("Traitement"), (false, true, false));
        assert_eq!(category_flags("VIREMENT"), (false, false, true));
        assert_eq!(category_flags("Restaurant"), (false, false, false));
        assert!(is_uncategorized("non categorise"));
        assert!(!is_uncategorized("Inconnu"));
    }

    #[test]
    fn amounts_to_cents() {
        assert_eq!(cents("-12.50").unwrap(), (Money::from_cents(-1250), false));
        assert_eq!(cents("100.00").unwrap(), (Money::from_cents(10000), false));
        assert_eq!(cents("1.005").unwrap(), (Money::from_cents(101), true));
        assert!(cents("abc").is_err());
        assert_eq!(decimal_text("0.0550").unwrap(), "0.055");
        assert_eq!(decimal_text("0.0000").unwrap(), "0");
    }

    #[test]
    fn finds_runs_of_identical_balances() {
        let points = [
            (day(1), 100),
            (day(2), 500),
            (day(3), 500),
            (day(4), 500),
            (day(5), 500),
            (day(6), 500),
            (day(7), 200),
            (day(8), 200),
        ];
        assert_eq!(
            identical_runs(&points, 5),
            vec![IdenticalRun {
                from: day(2),
                to: day(6),
                points: 5
            }]
        );
        assert!(identical_runs(&points, 6).is_empty());
        assert!(identical_runs(&[], 5).is_empty());
        assert_eq!(
            identical_runs(&points[1..6], 5).len(),
            1,
            "run at the very end"
        );
    }
}
