//! Small helpers that behave like the JVM, so that a CSV file gives exactly the same labels as
//! in the Kotlin app (otherwise fingerprints differ and duplicates would be imported).
//!
//! - Kotlin `trim()` / `isBlank()` do not use the same whitespace set as Rust `str::trim()`.
//! - The regexes of a format are written in Java syntax: `\d`, `\s`, `\w`, `\b` are ASCII in
//!   Java but Unicode in Rust, and replacements use `$1` with different rules.

use regex::{Regex, RegexBuilder};

/// Kotlin `Char.isWhitespace()`: Unicode space separators (including the non-breaking spaces),
/// line / paragraph separators, `\t \n \x0B \x0C \r` and `\x1C..=\x1F`.
/// Rust's `char::is_whitespace` differs on two points: it includes U+0085 and excludes
/// `\x1C..=\x1F`.
pub fn is_kotlin_whitespace(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || ('\u{1C}'..='\u{1F}').contains(&c)
}

/// Kotlin `String.trim()`.
pub fn kotlin_trim(text: &str) -> &str {
    text.trim_matches(is_kotlin_whitespace)
}

/// Kotlin `String.isBlank()`.
pub fn is_blank(text: &str) -> bool {
    text.chars().all(is_kotlin_whitespace)
}

/// Java `\s` (ASCII only), used by the "normalize whitespace" rules.
pub const JAVA_SPACE_CLASS: &str = r"[ \t\n\x0B\x0C\r]";

/// Compiles a regex written in Java syntax. `\d \D \s \S \w \W \b \B` are made ASCII like in
/// Java; the rest is passed as is (lookarounds and back-references are refused by the Rust
/// engine: the error message is returned).
pub fn compile_regex(pattern: &str, ignore_case: bool) -> Result<Regex, String> {
    RegexBuilder::new(&ascii_classes(pattern))
        .case_insensitive(ignore_case)
        .build()
        .map_err(|error| error.to_string())
}

/// Rewrites the Perl classes of a Java pattern into explicit ASCII classes.
fn ascii_classes(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.chars();
    // Depth of `[...]` (Java allows nested classes, like Rust).
    let mut class_depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(next) = chars.next() else {
                    out.push('\\');
                    break;
                };
                let in_class = class_depth > 0;
                let replacement = match (next, in_class) {
                    ('d', false) => Some("[0-9]"),
                    ('D', false) => Some("[^0-9]"),
                    ('s', false) => Some(r"[ \t\n\x0B\x0C\r]"),
                    ('S', false) => Some(r"[^ \t\n\x0B\x0C\r]"),
                    ('w', false) => Some("[0-9A-Za-z_]"),
                    ('W', false) => Some("[^0-9A-Za-z_]"),
                    ('b', false) => Some(r"(?-u:\b)"),
                    ('B', false) => Some(r"(?-u:\B)"),
                    ('d', true) => Some("0-9"),
                    ('s', true) => Some(r" \t\n\x0B\x0C\r"),
                    ('w', true) => Some("0-9A-Za-z_"),
                    _ => None,
                };
                match replacement {
                    Some(text) => out.push_str(text),
                    None => {
                        out.push('\\');
                        out.push(next);
                    }
                }
            }
            '[' => {
                class_depth += 1;
                out.push(c);
            }
            ']' if class_depth > 0 => {
                class_depth -= 1;
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Converts a Java replacement string (`Matcher.replaceAll`) into the Rust syntax used by
/// `Regex::replace_all`:
/// - `\x` is a literal `x`;
/// - `$12` refers to group 12 if it exists, otherwise to group 1 followed by "2" (Java reads
///   digits as long as the group number exists);
/// - `${name}` refers to a named group;
/// - a literal `$` becomes `$$` for Rust.
pub fn java_replacement(replacement: &str, regex: &Regex) -> Result<String, String> {
    let group_count = regex.captures_len() - 1;
    let mut out = String::with_capacity(replacement.len() + 8);
    let chars: Vec<char> = replacement.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                let Some(&next) = chars.get(i + 1) else {
                    return Err("character to be escaped is missing".to_string());
                };
                push_literal(&mut out, next);
                i += 2;
            }
            '$' => {
                i += 1;
                if chars.get(i) == Some(&'{') {
                    let end = chars[i..]
                        .iter()
                        .position(|&c| c == '}')
                        .ok_or("named capturing group is missing trailing '}'")?;
                    let name: String = chars[i + 1..i + end].iter().collect();
                    if name.is_empty() || regex.capture_names().flatten().all(|n| n != name) {
                        return Err(format!("no group with name {{{name}}}"));
                    }
                    out.push_str(&format!("${{{name}}}"));
                    i += end + 1;
                    continue;
                }
                let Some(first) = chars.get(i).and_then(|c| c.to_digit(10)) else {
                    return Err("illegal group reference".to_string());
                };
                let mut group = first as usize;
                if group > group_count {
                    return Err(format!("no group {group}"));
                }
                i += 1;
                while let Some(digit) = chars.get(i).and_then(|c| c.to_digit(10)) {
                    let longer = group * 10 + digit as usize;
                    if longer > group_count {
                        break;
                    }
                    group = longer;
                    i += 1;
                }
                out.push_str(&format!("${{{group}}}"));
            }
            c => {
                push_literal(&mut out, c);
                i += 1;
            }
        }
    }
    Ok(out)
}

fn push_literal(out: &mut String, c: char) {
    if c == '$' {
        out.push_str("$$");
    } else {
        out.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_like_kotlin() {
        assert_eq!(kotlin_trim("\u{A0} abc\t\u{202F}"), "abc");
        assert_eq!(kotlin_trim("\u{1C}abc\u{1F}"), "abc");
        assert_eq!(kotlin_trim("\u{85}abc"), "\u{85}abc");
        assert!(is_blank(" \u{A0}\t"));
        assert!(!is_blank(" a "));
    }

    #[test]
    fn perl_classes_are_ascii() {
        let digits = compile_regex(r"(\d{2}\.\d{2})$", false).unwrap();
        assert_eq!(
            digits
                .captures("TPV 30.12")
                .unwrap()
                .get(1)
                .unwrap()
                .as_str(),
            "30.12"
        );
        // Arabic-Indic digits are digits for Rust's `\d`, not for Java's.
        assert!(!digits.is_match("TPV ٣٠.١٢"));
        let space = compile_regex(r"\s+", false).unwrap();
        assert_eq!(space.replace_all("A\u{A0}B  C", " "), "A\u{A0}B C");
        let class = compile_regex(r"[\d.]+", false).unwrap();
        assert_eq!(class.find("x 12.5 y").unwrap().as_str(), "12.5");
        let word = compile_regex(r"\b(\d{2}\.\d{2})\b", false).unwrap();
        assert!(word.is_match("CB 30.12 PARIS"));
        assert!(compile_regex(r"\\d", false).unwrap().is_match(r"\d"));
    }

    #[test]
    fn case_insensitive_and_errors() {
        assert!(
            compile_regex("prélèvement", true)
                .unwrap()
                .is_match("PRÉLÈVEMENT")
        );
        assert!(compile_regex("(?<=a)b", false).is_err());
        assert!(compile_regex("(", false).is_err());
    }

    #[test]
    fn replacement_like_java() {
        let regex = compile_regex(r"(\d+)-(\d+)", false).unwrap();
        let convert = |repl: &str| java_replacement(repl, &regex).unwrap();
        assert_eq!(
            regex.replace_all("12-34", convert("$2/$1").as_str()),
            "34/12"
        );
        // Group 12 does not exist: group 1 followed by "2".
        assert_eq!(regex.replace_all("12-34", convert("$12").as_str()), "122");
        assert_eq!(regex.replace_all("12-34", convert(r"\$1").as_str()), "$1");
        assert_eq!(regex.replace_all("12-34", convert("x$1a").as_str()), "x12a");
        assert!(java_replacement("$3", &regex).is_err());
        assert!(java_replacement("$x", &regex).is_err());
        assert!(java_replacement("a\\", &regex).is_err());
        let named = compile_regex(r"(?<day>\d+)", false).unwrap();
        let repl = java_replacement("[${day}]", &named).unwrap();
        assert_eq!(named.replace_all("7", repl.as_str()), "[7]");
        assert!(java_replacement("${month}", &named).is_err());
    }
}
