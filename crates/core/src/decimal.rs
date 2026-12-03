//! Exact decimal numbers (quantities, prices, rates) and parsing of numbers typed by the user.

use std::fmt;
use std::str::FromStr;

pub use rust_decimal::Decimal;

/// Why a number typed by the user was rejected. The UI shows the text of `i18n_key()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    Empty,
    NotANumber,
    TooManyDecimals,
    TooLarge,
    /// Outside the allowed bounds (a share of 0 % or more than 100 %…).
    OutOfRange,
}

impl InputError {
    pub fn i18n_key(self) -> &'static str {
        match self {
            InputError::Empty => "input_error.empty",
            InputError::NotANumber => "input_error.not_a_number",
            InputError::TooManyDecimals => "input_error.too_many_decimals",
            InputError::TooLarge => "input_error.too_large",
            InputError::OutOfRange => "input_error.out_of_range",
        }
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            InputError::Empty => "no value",
            InputError::NotANumber => "not a number",
            InputError::TooManyDecimals => "2 decimals maximum",
            InputError::TooLarge => "number too large",
            InputError::OutOfRange => "value out of range",
        };
        f.write_str(message)
    }
}

impl std::error::Error for InputError {}

/// Parses a number typed by the user: "1 234,56", "1.234,56", "1,234.56", "-12.5", "12 €".
/// No limit on the number of decimals (quantities, prices).
pub fn parse_user_input(input: &str) -> Result<Decimal, InputError> {
    let canonical = canonical_number(input)?;
    Decimal::from_str(&canonical).map_err(|_| InputError::TooLarge)
}

/// Parses a percentage typed by the user and returns it as a fraction: "3,25" -> 0.0325.
/// Rates are stored as fractions; only the UI shows them as percentages.
pub fn parse_percent_input(input: &str) -> Result<Decimal, InputError> {
    let percent = parse_user_input(input)?;
    Ok(percent / Decimal::ONE_HUNDRED)
}

/// Rewrites user input as "-1234.56": euro sign and spaces removed, thousands separators
/// removed, decimal separator turned into '.'.
fn canonical_number(input: &str) -> Result<String, InputError> {
    let cleaned: String = input
        .trim()
        .chars()
        .filter(|c| !matches!(c, '€' | ' ' | '\u{a0}' | '\u{202f}'))
        .collect();
    if cleaned.is_empty() {
        return Err(InputError::Empty);
    }

    let (sign, digits) = match cleaned.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", cleaned.strip_prefix('+').unwrap_or(&cleaned)),
    };
    let decimal_separator = decimal_separator(digits);

    let mut number = String::from(sign);
    for c in digits.chars() {
        if c.is_ascii_digit() {
            number.push(c);
        } else if Some(c) == decimal_separator {
            number.push('.');
        } else if c == '.' || c == ',' {
            // Thousands separator: dropped.
        } else {
            return Err(InputError::NotANumber);
        }
    }
    let has_digit = number.chars().any(|c| c.is_ascii_digit());
    if !has_digit || number.matches('.').count() > 1 {
        return Err(InputError::NotANumber);
    }
    Ok(number)
}

/// The decimal separator used in `digits`, if any:
/// - when both '.' and ',' appear, the one that appears last ("1.234,56" -> ',');
/// - otherwise the only one present, if it appears exactly once ("12,5" -> ',', "1,234,567" -> none).
fn decimal_separator(digits: &str) -> Option<char> {
    match (digits.rfind('.'), digits.rfind(',')) {
        (Some(dot), Some(comma)) => Some(if dot > comma { '.' } else { ',' }),
        (Some(_), None) => (digits.matches('.').count() == 1).then_some('.'),
        (None, Some(_)) => (digits.matches(',').count() == 1).then_some(','),
        (None, None) => None,
    }
}

/// For charts only (never for amounts kept or added up).
pub fn to_f64(value: Decimal) -> f64 {
    use rust_decimal::prelude::ToPrimitive as _;
    value.to_f64().unwrap_or(0.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    #[test]
    fn parses_all_separator_styles() {
        assert_eq!(parse_user_input("1 234,56"), Ok(dec("1234.56")));
        assert_eq!(parse_user_input("1.234,56"), Ok(dec("1234.56")));
        assert_eq!(parse_user_input("1,234.56"), Ok(dec("1234.56")));
        assert_eq!(parse_user_input("1,234,567"), Ok(dec("1234567")));
        assert_eq!(parse_user_input("0,00012345"), Ok(dec("0.00012345")));
        assert_eq!(parse_user_input("+3"), Ok(dec("3")));
        assert_eq!(parse_user_input("-12.5 €"), Ok(dec("-12.5")));
    }

    #[test]
    fn rejects_invalid_input() {
        assert_eq!(parse_user_input(""), Err(InputError::Empty));
        assert_eq!(parse_user_input("   "), Err(InputError::Empty));
        assert_eq!(parse_user_input("abc"), Err(InputError::NotANumber));
        assert_eq!(parse_user_input("-"), Err(InputError::NotANumber));
        assert_eq!(parse_user_input("12-3"), Err(InputError::NotANumber));
        assert_eq!(parse_user_input("1.2.3,4.5"), Err(InputError::NotANumber));
        assert_eq!(
            parse_user_input("99999999999999999999999999999999"),
            Err(InputError::TooLarge)
        );
    }

    #[test]
    fn percent_is_returned_as_a_fraction() {
        assert_eq!(parse_percent_input("3,25"), Ok(dec("0.0325")));
        assert_eq!(parse_percent_input("100"), Ok(dec("1")));
    }
}
