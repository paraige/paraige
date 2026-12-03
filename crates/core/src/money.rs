//! Exact money amounts, stored in cents.

use std::iter::Sum;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

use anyhow::anyhow;
use rust_decimal::RoundingStrategy;
use rust_decimal::prelude::ToPrimitive;

use crate::decimal::{self, Decimal, InputError};

/// An amount of money in cents (like a `BigDecimal` with scale 2). All money logic uses it;
/// `f64` is only used to feed charts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Money(i64);

impl Money {
    pub const ZERO: Money = Money(0);

    pub fn from_cents(cents: i64) -> Money {
        Money(cents)
    }

    pub fn cents(self) -> i64 {
        self.0
    }

    /// Rounds half away from zero to the cent (same as Postgres `NUMERIC(18,2)`).
    pub fn try_from_decimal(value: Decimal) -> anyhow::Result<Money> {
        value
            .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
            .checked_mul(Decimal::ONE_HUNDRED)
            .and_then(|cents| cents.to_i64())
            .map(Money)
            .ok_or_else(|| anyhow!("amount out of range: {value}"))
    }

    pub fn to_decimal(self) -> Decimal {
        Decimal::new(self.0, 2)
    }

    /// Amount in euros as a float, for charts only.
    pub fn to_f64(self) -> f64 {
        self.0 as f64 / 100.0
    }

    pub fn abs(self) -> Money {
        Money(self.0.abs())
    }

    pub fn is_negative(self) -> bool {
        self.0 < 0
    }

    pub fn is_positive(self) -> bool {
        self.0 > 0
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// -12.50 -> "-12.5", 100.00 -> "100", 0 -> "0", -0.05 -> "-0.05".
    /// Same as Java `BigDecimal.stripTrailingZeros().toPlainString()` (used by fingerprints).
    pub fn plain_string(self) -> String {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        let (units, cents) = (abs / 100, abs % 100);
        if cents == 0 {
            format!("{sign}{units}")
        } else if cents % 10 == 0 {
            format!("{sign}{units}.{}", cents / 10)
        } else {
            format!("{sign}{units}.{cents:02}")
        }
    }

    /// Parses an amount typed by the user: "1 234,56", "-12.5", "1.234,56", "1,234.56", "12 €".
    /// At most 2 decimals.
    pub fn parse_user_input(input: &str) -> Result<Money, InputError> {
        let value = decimal::parse_user_input(input)?;
        if value.scale() > 2 {
            return Err(InputError::TooManyDecimals);
        }
        Money::try_from_decimal(value).map_err(|_| InputError::TooLarge)
    }

    /// `self × rate`, rounded half away from zero to the cent (interest, for example).
    pub fn mul_decimal(self, rate: Decimal) -> anyhow::Result<Money> {
        let product = self
            .to_decimal()
            .checked_mul(rate)
            .ok_or_else(|| anyhow!("amount out of range: {} × {rate}", self.plain_string()))?;
        Money::try_from_decimal(product)
    }
}

impl Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0 + other.0)
    }
}

impl Sub for Money {
    type Output = Money;
    fn sub(self, other: Money) -> Money {
        Money(self.0 - other.0)
    }
}

impl Neg for Money {
    type Output = Money;
    fn neg(self) -> Money {
        Money(-self.0)
    }
}

impl AddAssign for Money {
    fn add_assign(&mut self, other: Money) {
        self.0 += other.0;
    }
}

impl SubAssign for Money {
    fn sub_assign(&mut self, other: Money) {
        self.0 -= other.0;
    }
}

/// Allows `txs.iter().map(|tx| tx.amount).sum::<Money>()`.
impl Sum for Money {
    fn sum<I: Iterator<Item = Money>>(amounts: I) -> Money {
        amounts.fold(Money::ZERO, |total, amount| total + amount)
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    fn parse(input: &str) -> Result<i64, InputError> {
        Money::parse_user_input(input).map(Money::cents)
    }

    #[test]
    fn parses_user_input() {
        assert_eq!(parse("1 234,56"), Ok(123456));
        assert_eq!(parse("1.234,56"), Ok(123456));
        assert_eq!(parse("1,234.56"), Ok(123456));
        assert_eq!(parse("-12.5"), Ok(-1250));
        assert_eq!(parse("100"), Ok(10000));
        assert_eq!(parse("12 €"), Ok(1200));
        assert_eq!(parse("0,05"), Ok(5));
        assert_eq!(parse("1\u{202f}234,56\u{a0}€"), Ok(123456));
    }

    #[test]
    fn rejects_invalid_user_input() {
        assert_eq!(parse("12,345"), Err(InputError::TooManyDecimals));
        assert_eq!(parse("abc"), Err(InputError::NotANumber));
        assert_eq!(parse(""), Err(InputError::Empty));
        assert_eq!(parse("99999999999999999999"), Err(InputError::TooLarge));
    }

    #[test]
    fn plain_string_matches_java() {
        assert_eq!(Money::from_cents(-1250).plain_string(), "-12.5");
        assert_eq!(Money::from_cents(10000).plain_string(), "100");
        assert_eq!(Money::from_cents(0).plain_string(), "0");
        assert_eq!(Money::from_cents(-5).plain_string(), "-0.05");
        assert_eq!(Money::from_cents(123410).plain_string(), "1234.1");
    }

    #[test]
    fn decimal_conversions_round_half_away_from_zero() {
        let money = |text: &str| Money::try_from_decimal(Decimal::from_str(text).unwrap());
        assert_eq!(money("12.345").unwrap(), Money::from_cents(1235));
        assert_eq!(money("-12.345").unwrap(), Money::from_cents(-1235));
        assert_eq!(money("12.344").unwrap(), Money::from_cents(1234));
        assert_eq!(Money::from_cents(-1250).to_decimal().to_string(), "-12.50");
    }

    #[test]
    fn multiplies_by_a_rate() {
        let rate = Decimal::from_str("0.0325").unwrap();
        // 1 000,00 € × 3,25 % = 32,50 €
        assert_eq!(
            Money::from_cents(100_000).mul_decimal(rate).unwrap(),
            Money::from_cents(3250)
        );
        // 10,01 € × 3,25 % = 0,325325 € -> 0,33 €
        assert_eq!(
            Money::from_cents(1001).mul_decimal(rate).unwrap(),
            Money::from_cents(33)
        );
    }

    #[test]
    fn arithmetic_and_sum() {
        let amounts = [
            Money::from_cents(1000),
            Money::from_cents(-250),
            Money::from_cents(5),
        ];
        assert_eq!(
            amounts.iter().copied().sum::<Money>(),
            Money::from_cents(755)
        );

        let mut total = Money::from_cents(100);
        total += Money::from_cents(50);
        total -= Money::from_cents(200);
        assert_eq!(total, Money::from_cents(-50));
        assert_eq!(-total, Money::from_cents(50));
        assert_eq!(total.abs(), Money::from_cents(50));
        assert!(total.is_negative() && !total.is_positive() && !total.is_zero());
        assert_eq!(Money::from_cents(-1250).to_f64(), -12.5);
    }
}
