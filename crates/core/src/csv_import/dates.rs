//! Dates written with Java patterns ("dd/MM/yyyy", "yyyy-MM-dd HH:mm:ss", "dd.MM"),
//! interpreted like `DateTimeFormatter.ofPattern` with the default (SMART) resolver.

use super::java_compat::kotlin_trim;
use crate::Date;

/// Fields read from a date text. The time, if any, is checked then dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DateFields {
    pub year: Option<i32>,
    pub month: Option<u8>,
    pub day: Option<u8>,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// `yyyy`: exactly 4 digits.
    Year4,
    /// `yy`: 2 digits, year 2000 + yy.
    Year2,
    /// `MM` (exactly 2 digits) or `M` (1 or 2 digits).
    Month {
        two_digits: bool,
    },
    /// `dd` or `d`.
    Day {
        two_digits: bool,
    },
    /// `HH` / `H`, `mm`, `ss`: read and range-checked, then ignored.
    Time {
        max: u32,
        two_digits: bool,
    },
    Literal(char),
}

/// Splits a Java pattern into tokens. `None` if it uses an unsupported letter or width.
fn tokenize(pattern: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // 'literal text'; '' is a single quote.
            if chars.get(i + 1) == Some(&'\'') {
                tokens.push(Token::Literal('\''));
                i += 2;
                continue;
            }
            i += 1;
            loop {
                match chars.get(i) {
                    None => return None,
                    Some('\'') if chars.get(i + 1) == Some(&'\'') => {
                        tokens.push(Token::Literal('\''));
                        i += 2;
                    }
                    Some('\'') => {
                        i += 1;
                        break;
                    }
                    Some(&other) => {
                        tokens.push(Token::Literal(other));
                        i += 1;
                    }
                }
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let count = chars[i..].iter().take_while(|&&other| other == c).count();
            let token = match (c, count) {
                ('y', 4) => Token::Year4,
                ('y', 2) => Token::Year2,
                ('M', 1 | 2) => Token::Month {
                    two_digits: count == 2,
                },
                ('d', 1 | 2) => Token::Day {
                    two_digits: count == 2,
                },
                ('H', 1 | 2) => Token::Time {
                    max: 23,
                    two_digits: count == 2,
                },
                ('m', 2) | ('s', 2) => Token::Time {
                    max: 59,
                    two_digits: true,
                },
                _ => return None,
            };
            tokens.push(token);
            i += count;
            continue;
        }
        // Optional sections and reserved characters of Java patterns.
        if matches!(c, '[' | ']' | '#' | '{' | '}') {
            return None;
        }
        tokens.push(Token::Literal(c));
        i += 1;
    }
    Some(tokens)
}

/// Parses `input` against a Java-style pattern. The whole input must be consumed.
/// Supported: yyyy (4 digits), yy (2 digits -> 2000+yy), MM / dd (exactly 2 digits),
/// M / d (1-2 digits), HH / mm / ss (2 digits, ignored), 'literal' in single quotes,
/// any other non-letter char literally.
pub fn parse_with_pattern(input: &str, pattern: &str) -> Option<DateFields> {
    let tokens = tokenize(pattern)?;
    let mut rest = input;
    let mut fields = DateFields::default();
    for token in tokens {
        match token {
            Token::Literal(c) => rest = rest.strip_prefix(c)?,
            Token::Year4 => {
                let (value, after) = digits(rest, 4, 4)?;
                fields.year = Some(value as i32);
                rest = after;
            }
            Token::Year2 => {
                let (value, after) = digits(rest, 2, 2)?;
                fields.year = Some(2000 + value as i32);
                rest = after;
            }
            Token::Month { two_digits } => {
                let (value, after) = digits(rest, if two_digits { 2 } else { 1 }, 2)?;
                if !(1..=12).contains(&value) {
                    return None;
                }
                fields.month = Some(value as u8);
                rest = after;
            }
            Token::Day { two_digits } => {
                let (value, after) = digits(rest, if two_digits { 2 } else { 1 }, 2)?;
                if !(1..=31).contains(&value) {
                    return None;
                }
                fields.day = Some(value as u8);
                rest = after;
            }
            Token::Time { max, two_digits } => {
                let (value, after) = digits(rest, if two_digits { 2 } else { 1 }, 2)?;
                if value > max {
                    return None;
                }
                rest = after;
            }
        }
    }
    rest.is_empty().then_some(fields)
}

/// Reads between `min` and `max` ASCII digits (as many as possible).
fn digits(text: &str, min: usize, max: usize) -> Option<(u32, &str)> {
    let count = text
        .bytes()
        .take(max)
        .take_while(u8::is_ascii_digit)
        .count();
    if count < min {
        return None;
    }
    let value = text[..count].parse().ok()?;
    Some((value, &text[count..]))
}

/// Builds the date like Java's SMART resolver: a day 29-31 past the end of the month is
/// moved to the last day (31/02/2025 -> 2025-02-28). Year 0 does not exist (year of era).
pub fn resolve(fields: DateFields) -> Option<Date> {
    let (year, month, day) = (fields.year?, fields.month?, fields.day?);
    if year < 1 {
        return None;
    }
    let year = i16::try_from(year).ok()?;
    let first = Date::new(year, month as i8, 1).ok()?;
    let day = (day as i8).min(first.days_in_month());
    Date::new(year, month as i8, day).ok()
}

/// First pattern giving a valid date (the input is trimmed first).
pub fn parse_date(input: &str, patterns: &[String]) -> Option<Date> {
    let input = kotlin_trim(input);
    if input.is_empty() {
        return None;
    }
    patterns
        .iter()
        .find_map(|pattern| resolve(parse_with_pattern(input, pattern)?))
}

/// A pattern of `datePatterns`: supported, with a year, a month and a day.
pub fn is_supported_date_pattern(pattern: &str) -> bool {
    tokenize(pattern).is_some_and(|tokens| {
        tokens
            .iter()
            .any(|t| matches!(t, Token::Year4 | Token::Year2))
            && has_month_and_day(&tokens)
    })
}

/// The token pattern of the date read in the label: supported, with a month and a day.
pub fn is_supported_token_pattern(pattern: &str) -> bool {
    tokenize(pattern).is_some_and(|tokens| has_month_and_day(&tokens))
}

fn has_month_and_day(tokens: &[Token]) -> bool {
    tokens.iter().any(|t| matches!(t, Token::Month { .. }))
        && tokens.iter().any(|t| matches!(t, Token::Day { .. }))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn patterns(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn supported_tokens() {
        let p = patterns(&["dd/MM/yyyy"]);
        assert_eq!(parse_date("14/03/2025", &p), Some(date(2025, 3, 14)));
        assert_eq!(parse_date(" 14/03/2025 ", &p), Some(date(2025, 3, 14)));
        assert_eq!(parse_date("4/03/2025", &p), None);
        let p = patterns(&["d/M/yyyy"]);
        assert_eq!(parse_date("4/3/2025", &p), Some(date(2025, 3, 4)));
        assert_eq!(parse_date("14/12/2025", &p), Some(date(2025, 12, 14)));
        let p = patterns(&["yyyy-MM-dd HH:mm:ss"]);
        assert_eq!(
            parse_date("2025-03-14 08:00:01", &p),
            Some(date(2025, 3, 14))
        );
        assert_eq!(parse_date("2025-03-14 24:00:01", &p), None);
        let p = patterns(&["dd.MM.yy"]);
        assert_eq!(parse_date("12.03.25", &p), Some(date(2025, 3, 12)));
        let p = patterns(&["yyyyMMdd"]);
        assert_eq!(parse_date("20250314", &p), Some(date(2025, 3, 14)));
        let p = patterns(&["dd 'de' MM yyyy"]);
        assert_eq!(parse_date("14 de 03 2025", &p), Some(date(2025, 3, 14)));
    }

    #[test]
    fn whole_input_must_be_consumed() {
        let p = patterns(&["dd/MM/yyyy"]);
        assert_eq!(parse_date("14/03/2025x", &p), None);
        assert_eq!(parse_date("14/03/25", &p), None);
        assert_eq!(parse_date("", &p), None);
    }

    #[test]
    fn first_matching_pattern_wins() {
        let p = patterns(&["yyyy-MM-dd", "dd/MM/yyyy"]);
        assert_eq!(parse_date("14/03/2025", &p), Some(date(2025, 3, 14)));
        assert_eq!(parse_date("2025-03-14", &p), Some(date(2025, 3, 14)));
    }

    #[test]
    fn smart_resolver_clamps_the_day() {
        let p = patterns(&["dd/MM/yyyy"]);
        assert_eq!(parse_date("31/02/2025", &p), Some(date(2025, 2, 28)));
        assert_eq!(parse_date("31/04/2024", &p), Some(date(2024, 4, 30)));
        assert_eq!(parse_date("32/01/2025", &p), None);
        assert_eq!(parse_date("01/13/2025", &p), None);
        assert_eq!(parse_date("01/01/0000", &p), None);
    }

    #[test]
    fn unsupported_patterns() {
        assert!(is_supported_date_pattern("dd/MM/yyyy"));
        assert!(!is_supported_date_pattern("dd/MMM/yyyy"));
        assert!(!is_supported_date_pattern("dd/MM/uuuu"));
        assert!(!is_supported_date_pattern("dd/MM"));
        assert!(!is_supported_date_pattern("[dd/MM/yyyy]"));
        assert!(!is_supported_date_pattern("dd/MM/yyyy 'x"));
        assert!(is_supported_token_pattern("dd.MM"));
        assert!(!is_supported_token_pattern("dd"));
        assert_eq!(parse_with_pattern("14/03", "dd/MMM"), None);
        assert_eq!(
            parse_with_pattern("30.12", "dd.MM"),
            Some(DateFields {
                year: None,
                month: Some(12),
                day: Some(30)
            })
        );
    }
}
