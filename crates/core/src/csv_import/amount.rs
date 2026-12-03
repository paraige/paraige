//! Amounts of a CSV cell: exact port of the Kotlin `parseAmount`.

use std::str::FromStr as _;

use super::format::{AmountSignPolicy, ParseRules};
use super::java_compat::kotlin_trim;
use crate::Decimal;

/// Parses an amount cell ("-1 234,56 €", "(12,34)"…) with the rules of the format.
/// `try_standard_first`: used for balance cells, which some banks format differently from
/// the amounts (Boursobank: "1234.56" next to "-12,50").
pub fn parse_amount(raw: &str, rules: &ParseRules, try_standard_first: bool) -> Option<Decimal> {
    let original = kotlin_trim(raw);
    if original.is_empty() {
        return None;
    }
    let mut text = original;
    let mut negative = false;
    if rules.amount_sign_policy == AmountSignPolicy::NegativeIfParenthesis
        && text.starts_with('(')
        && text.ends_with(')')
        && text.len() >= 2
    {
        negative = true;
        text = kotlin_trim(&text[1..text.len() - 1]);
    }

    // Keep digits, signs and the decimal separator only (currency symbols, spaces, thousands
    // separators… disappear), then use '.' as decimal separator.
    let cleaned: String = text
        .chars()
        .filter(|&c| c.is_ascii_digit() || c == '-' || c == '+' || c == rules.decimal_separator)
        .map(|c| if c == rules.decimal_separator { '.' } else { c })
        .collect();

    let value = if try_standard_first {
        parse_standard(original).or_else(|| parse_standard(&cleaned))
    } else {
        parse_standard(&cleaned)
    }?;

    let mut value = if negative { -value } else { value };
    if rules.amount_sign_policy == AmountSignPolicy::Invert {
        value = -value;
    }
    Some(value)
}

/// Like Java `new BigDecimal(String)`: `[+-]digits[.digits][e[+-]digits]`, ".5" and "5." too.
pub fn parse_standard(text: &str) -> Option<Decimal> {
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let (negative, unsigned) = match mantissa.as_bytes().first() {
        Some(b'-') => (true, &mantissa[1..]),
        Some(b'+') => (false, &mantissa[1..]),
        _ => (false, mantissa),
    };
    let (int_part, frac_part) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if int_part.len() + frac_part.len() == 0 || !all_digits(int_part) || !all_digits(frac_part) {
        return None;
    }
    let int_part = if int_part.is_empty() { "0" } else { int_part };
    let mut value = Decimal::from_str(&format!("{int_part}.{frac_part}"))
        .or_else(|_| Decimal::from_str(int_part))
        .ok()?;
    if let Some(exponent) = exponent {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits.is_empty() || !all_digits(digits) {
            return None;
        }
        let power: i64 = exponent
            .strip_prefix('+')
            .unwrap_or(exponent)
            .parse()
            .ok()?;
        value = Decimal::from_scientific(&format!("{value}e{power}")).ok()?;
    }
    Some(if negative { -value } else { value })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn rules(policy: AmountSignPolicy) -> ParseRules {
        ParseRules {
            amount_sign_policy: policy,
            ..ParseRules::default()
        }
    }

    #[test]
    fn table_of_the_fiche() {
        let parens = rules(AmountSignPolicy::NegativeIfParenthesis);
        let standard = rules(AmountSignPolicy::AsIs);
        let invert = rules(AmountSignPolicy::Invert);
        assert_eq!(parse_amount("(12,34)", &parens, false), Some(dec("-12.34")));
        assert_eq!(
            parse_amount("-1 234,56 €", &standard, false),
            Some(dec("-1234.56"))
        );
        assert_eq!(
            parse_amount("1234.56", &standard, true),
            Some(dec("1234.56"))
        );
        assert_eq!(parse_amount("12,5", &invert, false), Some(dec("-12.5")));
        assert_eq!(parse_amount("abc", &standard, false), None);
    }

    #[test]
    fn separators_and_spaces() {
        let standard = rules(AmountSignPolicy::AsIs);
        assert_eq!(
            parse_amount("1\u{A0}234,56", &standard, false),
            Some(dec("1234.56"))
        );
        assert_eq!(
            parse_amount("+2 500,00", &standard, false),
            Some(dec("2500"))
        );
        // Without try_standard_first, '.' is not the decimal separator: dropped.
        assert_eq!(
            parse_amount("1234.56", &standard, false),
            Some(dec("123456"))
        );
        // The balance falls back to the format rules.
        assert_eq!(
            parse_amount("1 234,56", &standard, true),
            Some(dec("1234.56"))
        );
        assert_eq!(parse_amount("   ", &standard, false), None);
        assert_eq!(parse_amount("--1", &standard, false), None);
        let dot = ParseRules {
            decimal_separator: '.',
            thousands_separator: Some(','),
            ..ParseRules::default()
        };
        assert_eq!(parse_amount("1,234.56", &dot, false), Some(dec("1234.56")));
    }

    #[test]
    fn java_big_decimal_syntax() {
        assert_eq!(parse_standard("12"), Some(dec("12")));
        assert_eq!(parse_standard("-.5"), Some(dec("-0.5")));
        assert_eq!(parse_standard("5."), Some(dec("5")));
        assert_eq!(parse_standard("+1.25"), Some(dec("1.25")));
        assert_eq!(parse_standard("1.5e2"), Some(dec("150")));
        assert_eq!(parse_standard("15E-1"), Some(dec("1.5")));
        assert_eq!(parse_standard(""), None);
        assert_eq!(parse_standard("."), None);
        assert_eq!(parse_standard("1,5"), None);
        assert_eq!(parse_standard("1e"), None);
        assert_eq!(parse_standard("1 234"), None);
    }
}
