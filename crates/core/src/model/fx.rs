//! Exchange rates (RUST: NEXT.md, multi-currency): value of one unit of a currency in euros, per
//! day. The European Central Bank publishes them on working days; a day without a rate uses the
//! last one before it.

use crate::{Date, Decimal};

/// What one unit of `currency` was worth in euros on `date`: USD 0.92 means 1 USD = 0.92 EUR.
#[derive(Debug, Clone, PartialEq)]
pub struct FxRate {
    /// ISO 4217 code, upper case ("USD"). Never "EUR" (always 1).
    pub currency: String,
    pub date: Date,
    pub eur_per_unit: Decimal,
    /// "ecb" (through Frankfurter), or "manual".
    pub source: String,
}
