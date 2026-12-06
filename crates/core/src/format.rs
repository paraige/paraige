//! Formatting of amounts, percentages, numbers and dates for display, in French or English.
//!
//! - French: thousands separated by a narrow no-break space (U+202F), decimal comma,
//!   no-break space (U+00A0) before `€` and `%`: `1 234,56 €`, `12,5 %`.
//! - English: `,` for thousands, `.` for decimals, `€` first: `€1,234.56`, `12.5%`.
//!
//! Amounts are in the reference currency (`set_reference_currency`, euro by default), unless
//! a `*_in` function names another one. A currency with a common symbol shows it (`€`, `$`,
//! `£`, `¥`), any other its code (`1 234,56 CHF` / `CHF 1,234.56`). Currencies without minor
//! unit (JPY, KRW…) are shown without decimals; amounts are still stored in hundredths.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::settings::Locale;
use crate::{Date, Decimal, Money, YearMonth};

const NARROW_NBSP: char = '\u{202f}';
const NBSP: char = '\u{a0}';

/// The reference currency, its three ASCII letters packed (lock-free: read for every amount).
static REFERENCE: AtomicU32 = AtomicU32::new(pack(*b"EUR"));

const fn pack(code: [u8; 3]) -> u32 {
    (code[0] as u32) << 16 | (code[1] as u32) << 8 | code[2] as u32
}

/// Currency of the amounts formatted without one (call when the settings change). Anything
/// but three ASCII capital letters is ignored.
pub fn set_reference_currency(code: &str) {
    if let Ok(bytes) = <[u8; 3]>::try_from(code.as_bytes())
        && bytes.iter().all(u8::is_ascii_uppercase)
    {
        REFERENCE.store(pack(bytes), Ordering::Relaxed);
    }
}

/// The reference currency of the formatting ("EUR").
pub fn reference_currency() -> String {
    let packed = REFERENCE.load(Ordering::Relaxed);
    [(packed >> 16) as u8, (packed >> 8) as u8, packed as u8]
        .iter()
        .map(|byte| *byte as char)
        .collect()
}

/// Symbol of a currency, when it has an unambiguous one.
pub fn currency_symbol(code: &str) -> Option<&'static str> {
    match code {
        "EUR" => Some("€"),
        "USD" => Some("$"),
        "GBP" => Some("£"),
        "JPY" => Some("¥"),
        _ => None,
    }
}

/// What stands for the currency beside an amount or a field: its symbol, else its code.
pub fn currency_label(code: &str) -> String {
    currency_symbol(code).map_or_else(|| code.to_string(), str::to_string)
}

/// Currencies without minor unit (ISO 4217), shown without decimals.
const NO_DECIMALS: [&str; 17] = [
    "BIF", "CLP", "DJF", "GNF", "ISK", "JPY", "KMF", "KRW", "PYG", "RWF", "UGX", "UYI", "VND",
    "VUV", "XAF", "XOF", "XPF",
];

/// Decimals shown for an amount in `code`: 0 or 2.
pub fn currency_decimals(code: &str) -> u32 {
    if NO_DECIMALS.contains(&code) { 0 } else { 2 }
}

/// `1 234,56 €` / `€1,234.56`; negative: `-12,50 €` / `-€12.50`.
pub fn money(amount: Money, locale: Locale) -> String {
    money_in(amount, &reference_currency(), locale)
}

/// [`money`] in another currency: `1 234,56 $`, `1 234 ¥`, `12,50 CHF` / `$1,234.56`.
pub fn money_in(amount: Money, currency: &str, locale: Locale) -> String {
    let sign = if amount.is_negative() { "-" } else { "" };
    money_with_sign(amount, sign, currency, locale)
}

/// Like [`money`], with a `+` in front of positive amounts: `+1 234,56 €` / `+€1,234.56`.
pub fn money_signed(amount: Money, locale: Locale) -> String {
    money_signed_in(amount, &reference_currency(), locale)
}

/// [`money_signed`] in another currency.
pub fn money_signed_in(amount: Money, currency: &str, locale: Locale) -> String {
    let sign = if amount.is_negative() {
        "-"
    } else if amount.is_positive() {
        "+"
    } else {
        ""
    };
    money_with_sign(amount, sign, currency, locale)
}

/// Whole euros, rounded (half away from zero), for estimates: `1 136 300 €` / `€1,136,300`.
/// `signed`: a `+` in front of positive amounts.
pub fn money_whole(amount: Money, signed: bool, locale: Locale) -> String {
    let cents = amount.cents();
    let euros = (cents.unsigned_abs() + 50) / 100;
    let sign = if cents < 0 && euros > 0 {
        "-"
    } else if signed && euros > 0 {
        "+"
    } else {
        ""
    };
    let number = group_thousands(&euros.to_string(), locale);
    with_currency(sign, &number, &reference_currency(), locale)
}

fn money_with_sign(amount: Money, sign: &str, currency: &str, locale: Locale) -> String {
    let cents = amount.cents().unsigned_abs();
    let number = if currency_decimals(currency) == 0 {
        // Whole units, rounded half away from zero; no "-" left for "-0".
        let units = (cents + 50) / 100;
        let sign = if units == 0 { "" } else { sign };
        return with_currency(
            sign,
            &group_thousands(&units.to_string(), locale),
            currency,
            locale,
        );
    } else {
        let units = group_thousands(&(cents / 100).to_string(), locale);
        format!("{units}{}{:02}", decimal_separator(locale), cents % 100)
    };
    with_currency(sign, &number, currency, locale)
}

/// Short amount for chart axes: `950 €`, `12,3 k€`, `1,2 M€` / `€950`, `€12.3k`, `€1.2M`.
pub fn money_compact(euros: f64, locale: Locale) -> String {
    let abs = euros.abs();
    let (number, suffix) = if abs.round() < 1_000.0 {
        (format!("{abs:.0}"), "")
    } else if abs < 999_950.0 {
        (one_decimal(abs / 1_000.0, locale), "k")
    } else {
        (one_decimal(abs / 1_000_000.0, locale), "M")
    };
    let sign = if euros < 0.0 && number != "0" {
        "-"
    } else {
        ""
    };
    let currency = reference_currency();
    match (currency_symbol(&currency), locale) {
        (Some(symbol), Locale::Fr) => format!("{sign}{number}{NBSP}{suffix}{symbol}"),
        (Some(symbol), Locale::En) => format!("{sign}{symbol}{number}{suffix}"),
        (None, Locale::Fr) if suffix.is_empty() => format!("{sign}{number}{NBSP}{currency}"),
        (None, Locale::Fr) => format!("{sign}{number}{NBSP}{suffix}{NBSP}{currency}"),
        (None, Locale::En) => format!("{sign}{currency}{NBSP}{number}{suffix}"),
    }
}

/// One decimal, without a trailing ",0": 12.34 -> "12,3", 12.0 -> "12".
fn one_decimal(value: f64, locale: Locale) -> String {
    let text = format!("{value:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text);
    text.replace('.', &decimal_separator(locale).to_string())
}

/// A value already in percent: 12.5 -> `12,5 %` / `12.5%`.
pub fn percent(value: f64, decimals: usize, locale: Locale) -> String {
    let mut text = format!("{value:.decimals$}");
    // "-0.0" (a tiny negative value rounded to zero) is shown as "0.0".
    if text.starts_with('-') && text[1..].chars().all(|c| c == '0' || c == '.') {
        text.remove(0);
    }
    match locale {
        Locale::Fr => format!("{}{NBSP}%", text.replace('.', ",")),
        Locale::En => format!("{text}%"),
    }
}

/// A quantity or a price, rounded to `max_decimals`, trailing zeros removed:
/// `0,5`, `1 234,123456` / `0.5`, `1,234.123456`.
pub fn decimal(value: Decimal, max_decimals: u32, locale: Locale) -> String {
    let rounded = value.round_dp(max_decimals);
    if rounded.is_zero() {
        return "0".to_string();
    }
    let text = rounded.normalize().to_string();
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (integer, fraction) = match unsigned.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (unsigned, None),
    };
    let mut result = format!("{sign}{}", group_thousands(integer, locale));
    if let Some(fraction) = fraction {
        result.push(decimal_separator(locale));
        result.push_str(fraction);
    }
    result
}

/// A unit price, which may have more than 2 decimals: `0,1234 €`, `65 432,1 €` / `€0.1234`.
pub fn price(value: Decimal, max_decimals: u32, locale: Locale) -> String {
    price_in(value, max_decimals, &reference_currency(), locale)
}

/// [`price`] in another currency: `120,5 $` / `$120.5`.
pub fn price_in(value: Decimal, max_decimals: u32, currency: &str, locale: Locale) -> String {
    let number = decimal(value.abs(), max_decimals, locale);
    let sign = if value.is_sign_negative() && !value.is_zero() {
        "-"
    } else {
        ""
    };
    with_currency(sign, &number, currency, locale)
}

/// `14/03/2025` / `2025-03-14`.
pub fn date(value: Date, locale: Locale) -> String {
    match locale {
        Locale::Fr => format!(
            "{:02}/{:02}/{:04}",
            value.day(),
            value.month(),
            value.year()
        ),
        Locale::En => value.to_string(),
    }
}

/// The pattern of [`date`] for date fields and timestamps: `%d/%m/%Y` / `%Y-%m-%d`.
pub fn date_pattern(locale: Locale) -> &'static str {
    match locale {
        Locale::Fr => "%d/%m/%Y",
        Locale::En => "%Y-%m-%d",
    }
}

/// Date and time of a timestamp: `%d/%m/%Y %H:%M` / `%Y-%m-%d %H:%M`.
pub fn date_time_pattern(locale: Locale) -> &'static str {
    match locale {
        Locale::Fr => "%d/%m/%Y %H:%M",
        Locale::En => "%Y-%m-%d %H:%M",
    }
}

/// A file size in megabytes, one decimal: `12,3 Mo` / `12.3 MB`.
pub fn megabytes(bytes: u64, locale: Locale) -> String {
    let value = decimal(Decimal::from(bytes) / Decimal::from(1_048_576), 1, locale);
    match locale {
        Locale::Fr => format!("{value} Mo"),
        Locale::En => format!("{value} MB"),
    }
}

/// Example shown in an empty amount field: `1 234,56` / `1,234.56` (both are read either way).
pub fn amount_example(locale: Locale) -> &'static str {
    match locale {
        Locale::Fr => "1 234,56",
        Locale::En => "1,234.56",
    }
}

/// `mars 2025` / `March 2025`.
pub fn month_label(month: YearMonth, locale: Locale) -> String {
    let names = match locale {
        Locale::Fr => &MONTHS_FR,
        Locale::En => &MONTHS_EN,
    };
    format!("{} {}", names[month_position(month.month)], month.year)
}

/// Short month name, `month` in 1..=12: `janv.` / `Jan`.
pub fn month_short(month: i8, locale: Locale) -> &'static str {
    let names = match locale {
        Locale::Fr => &MONTHS_SHORT_FR,
        Locale::En => &MONTHS_SHORT_EN,
    };
    names[month_position(month)]
}

/// One-letter weekday, `index` 0 = Monday … 6 = Sunday: `L M M J V S D` / `M T W T F S S`.
pub fn weekday_short(index: usize, locale: Locale) -> &'static str {
    let names = match locale {
        Locale::Fr => &WEEKDAYS_FR,
        Locale::En => &WEEKDAYS_EN,
    };
    names[index]
}

const MONTHS_FR: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_SHORT_FR: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];
const MONTHS_SHORT_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS_FR: [&str; 7] = ["L", "M", "M", "J", "V", "S", "D"];
const WEEKDAYS_EN: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];

/// Position of a month (1..=12) in the name tables.
fn month_position(month: i8) -> usize {
    assert!((1..=12).contains(&month), "invalid month: {month}");
    (month - 1) as usize
}

fn decimal_separator(locale: Locale) -> char {
    match locale {
        Locale::Fr => ',',
        Locale::En => '.',
    }
}

/// "1234567" -> "1 234 567" (fr) / "1,234,567" (en). `digits` holds ASCII digits only.
fn group_thousands(digits: &str, locale: Locale) -> String {
    let separator = match locale {
        Locale::Fr => NARROW_NBSP,
        Locale::En => ',',
    };
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (position, digit) in digits.chars().enumerate() {
        if position > 0 && (digits.len() - position).is_multiple_of(3) {
            grouped.push(separator);
        }
        grouped.push(digit);
    }
    grouped
}

fn with_currency(sign: &str, number: &str, currency: &str, locale: Locale) -> String {
    match (currency_symbol(currency), locale) {
        (Some(symbol), Locale::Fr) => format!("{sign}{number}{NBSP}{symbol}"),
        (Some(symbol), Locale::En) => format!("{sign}{symbol}{number}"),
        (None, Locale::Fr) => format!("{sign}{number}{NBSP}{currency}"),
        (None, Locale::En) => format!("{sign}{currency}{NBSP}{number}"),
    }
}

#[cfg(test)]
mod whole_tests {
    use super::*;

    #[test]
    fn whole_euros() {
        let fr = |cents, signed| money_whole(Money::from_cents(cents), signed, Locale::Fr);
        let en = |cents, signed| money_whole(Money::from_cents(cents), signed, Locale::En);
        assert_eq!(
            fr(113_633_384, false),
            format!("1{NARROW_NBSP}136{NARROW_NBSP}334{NBSP}€")
        );
        assert_eq!(fr(-4_960, true), format!("-50{NBSP}€"));
        assert_eq!(fr(78_311_268, true), format!("+783{NARROW_NBSP}113{NBSP}€"));
        assert_eq!(fr(40, true), format!("0{NBSP}€"));
        assert_eq!(en(113_633_384, false), "€1,136,334");
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date as civil_date;

    use super::*;
    use crate::settings::Locale::{En, Fr};

    fn cents(value: i64) -> Money {
        Money::from_cents(value)
    }

    #[test]
    fn money_in_both_languages() {
        assert_eq!(money(cents(123456), Fr), "1\u{202f}234,56\u{a0}€");
        assert_eq!(money(cents(-1250), Fr), "-12,50\u{a0}€");
        assert_eq!(money(cents(0), Fr), "0,00\u{a0}€");
        assert_eq!(
            money(cents(123456789), Fr),
            "1\u{202f}234\u{202f}567,89\u{a0}€"
        );
        assert_eq!(money(cents(123456), En), "€1,234.56");
        assert_eq!(money(cents(-1250), En), "-€12.50");
        assert_eq!(money(cents(99), En), "€0.99");
    }

    #[test]
    fn signed_money() {
        assert_eq!(money_signed(cents(123456), Fr), "+1\u{202f}234,56\u{a0}€");
        assert_eq!(money_signed(cents(-1250), Fr), "-12,50\u{a0}€");
        assert_eq!(money_signed(cents(0), Fr), "0,00\u{a0}€");
        assert_eq!(money_signed(cents(123456), En), "+€1,234.56");
    }

    #[test]
    fn compact_money_for_axes() {
        assert_eq!(money_compact(950.0, Fr), "950\u{a0}€");
        assert_eq!(money_compact(12_340.0, Fr), "12,3\u{a0}k€");
        assert_eq!(money_compact(12_000.0, Fr), "12\u{a0}k€");
        assert_eq!(money_compact(1_234_567.0, Fr), "1,2\u{a0}M€");
        assert_eq!(money_compact(-12_340.0, Fr), "-12,3\u{a0}k€");
        assert_eq!(money_compact(999_990.0, Fr), "1\u{a0}M€");
        assert_eq!(money_compact(950.0, En), "€950");
        assert_eq!(money_compact(12_340.0, En), "€12.3k");
        assert_eq!(money_compact(1_234_567.0, En), "€1.2M");
        assert_eq!(money_compact(-0.2, En), "€0");
    }

    #[test]
    fn other_currencies() {
        assert_eq!(money_in(cents(123456), "USD", Fr), "1\u{202f}234,56\u{a0}$");
        assert_eq!(money_in(cents(-1250), "USD", En), "-$12.50");
        assert_eq!(
            money_in(cents(123456), "CHF", Fr),
            "1\u{202f}234,56\u{a0}CHF"
        );
        assert_eq!(money_in(cents(123456), "CHF", En), "CHF\u{a0}1,234.56");
        assert_eq!(money_in(cents(-1250), "SEK", En), "-SEK\u{a0}12.50");
        // Yen: no decimals, rounded.
        assert_eq!(money_in(cents(123450), "JPY", Fr), "1\u{202f}235\u{a0}¥");
        assert_eq!(money_in(cents(-40), "JPY", En), "¥0");
        assert_eq!(money_signed_in(cents(500), "GBP", En), "+£5.00");
        assert_eq!(price_in(Decimal::from(120), 4, "USD", Fr), "120\u{a0}$");
        assert_eq!(currency_label("USD"), "$");
        assert_eq!(currency_label("CHF"), "CHF");
        // Never set in the tests (global): the default is the euro.
        assert_eq!(reference_currency(), "EUR");
    }

    #[test]
    fn percentages() {
        assert_eq!(percent(12.5, 1, Fr), "12,5\u{a0}%");
        assert_eq!(percent(-3.25, 2, Fr), "-3,25\u{a0}%");
        assert_eq!(percent(-0.01, 1, Fr), "0,0\u{a0}%");
        assert_eq!(percent(12.5, 1, En), "12.5%");
        assert_eq!(percent(7.0, 0, En), "7%");
    }

    #[test]
    fn decimals_without_trailing_zeros() {
        let dec = |text: &str| Decimal::from_str(text).unwrap();
        assert_eq!(decimal(dec("0.50"), 6, Fr), "0,5");
        assert_eq!(decimal(dec("1234.123456"), 6, Fr), "1\u{202f}234,123456");
        assert_eq!(decimal(dec("-1234.5"), 2, Fr), "-1\u{202f}234,5");
        assert_eq!(decimal(dec("0.0000001"), 6, Fr), "0");
        assert_eq!(decimal(dec("0.50"), 6, En), "0.5");
        assert_eq!(decimal(dec("1234.123456"), 6, En), "1,234.123456");
        assert_eq!(decimal(dec("1200"), 2, En), "1,200");
    }

    #[test]
    fn prices_keep_their_decimals() {
        let dec = |text: &str| Decimal::from_str(text).unwrap();
        assert_eq!(price(dec("0.12345678"), 4, Fr), "0,1235\u{a0}€");
        assert_eq!(price(dec("65432.10"), 4, Fr), "65\u{202f}432,1\u{a0}€");
        assert_eq!(price(dec("65432.10"), 4, En), "€65,432.1");
    }

    #[test]
    fn dates_and_months() {
        assert_eq!(date(civil_date(2025, 3, 14), Fr), "14/03/2025");
        assert_eq!(date(civil_date(2025, 3, 14), En), "2025-03-14");
        assert_eq!(month_label(YearMonth::new(2025, 3), Fr), "mars 2025");
        assert_eq!(month_label(YearMonth::new(2025, 3), En), "March 2025");
        assert_eq!(month_short(1, Fr), "janv.");
        assert_eq!(month_short(8, Fr), "août");
        assert_eq!(month_short(12, En), "Dec");
        assert_eq!(weekday_short(0, Fr), "L");
        assert_eq!(weekday_short(3, Fr), "J");
        assert_eq!(weekday_short(6, En), "S");
    }

    #[test]
    fn file_sizes_follow_the_locale() {
        assert_eq!(megabytes(12_897_485, Fr), "12,3 Mo");
        assert_eq!(megabytes(12_897_485, En), "12.3 MB");
    }
}
