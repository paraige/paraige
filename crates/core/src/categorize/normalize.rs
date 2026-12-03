//! Label normalization, exactly as the Kotlin `Categorizer.norm` (Java regex semantics).

use std::sync::LazyLock;

use regex::Regex;

// ASCII classes on purpose: Java's \d and \s are ASCII-only, Rust's are Unicode.
static DIGITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]+\.?[0-9]+").expect("valid regex"));
static NOT_KEPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^A-Z0-9 \t\n\x0B\x0C\r.\-]").expect("valid regex"));
static SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ \t\n\x0B\x0C\r]{2,}").expect("valid regex"));

/// Upper case, numbers of 2 digits or more removed (dates, amounts, card numbers), only
/// `A-Z 0-9 space . -` kept (accented letters disappear), spaces collapsed, trimmed.
/// "TPV TOTAL 4381133 20.09" -> "TPV TOTAL".
pub fn normalize(raw: &str) -> String {
    let upper = raw.to_uppercase(); // "ß" -> "SS", like Kotlin
    let without_numbers = DIGITS.replace_all(&upper, "");
    let kept = NOT_KEPT.replace_all(&without_numbers, "");
    SPACES.replace_all(&kept, " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_results_as_the_kotlin_app() {
        let cases = [
            ("TPV QUEEN MAMMA 20.09", "TPV QUEEN MAMMA"),
            ("TPV TOTAL 4381133 20.09", "TPV TOTAL"),
            (
                "PAYPAL *GOOGLE YOUTUBE SU 07.10",
                "PAYPAL GOOGLE YOUTUBE SU",
            ),
            ("TPV MC DONALD'S 19.09", "TPV MC DONALDS"),
            ("Café de la Gare 1", "CAF DE LA GARE 1"),
            ("CB CARREFOUR 13/03", "CB CARREFOUR"),
            ("VIR SEPA 12.5", "VIR SEPA"),
            ("PRLV  SEPA   EDF", "PRLV SEPA EDF"),
            ("AB-CD.EF", "AB-CD.EF"),
            ("straße 2024", "STRASSE"),
            ("Prélèvement\u{a0}EDF", "PRLVEMENTEDF"),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize(raw), expected, "{raw:?}");
        }
    }
}
