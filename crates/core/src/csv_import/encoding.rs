//! Encoding of a CSV file: BOM, otherwise the candidate that decodes with the least garbage.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

/// Candidates without BOM, in order. windows-1252 is the superset of ISO-8859-1 used by
/// `encoding_rs` (the Kotlin app tried ISO-8859-1: no stored label contains a character where
/// the two differ).
const CANDIDATES: [&Encoding; 4] = [UTF_8, WINDOWS_1252, UTF_16LE, UTF_16BE];

/// Detects the encoding, decodes, strips a leading BOM. Returns (text, encoding name).
pub fn decode(bytes: &[u8]) -> (String, &'static str) {
    if let Some((encoding, bom_length)) = Encoding::for_bom(bytes) {
        let (text, _) = encoding.decode_without_bom_handling(&bytes[bom_length..]);
        return (text.into_owned(), encoding.name());
    }
    let mut best: Option<(String, &'static Encoding, usize)> = None;
    for encoding in CANDIDATES {
        let (text, _) = encoding.decode_without_bom_handling(bytes);
        let score = garbage_score(&text);
        if best
            .as_ref()
            .is_none_or(|(_, _, best_score)| score < *best_score)
        {
            best = Some((text.into_owned(), encoding, score));
        }
        if score == 0 {
            break;
        }
    }
    let (text, encoding, _) = best.expect("at least one candidate");
    (text, encoding.name())
}

/// 10 per replacement character, 3 per control character (except \n \r \t), 5 more per NUL.
fn garbage_score(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            '\u{FFFD}' => 10,
            '\0' => 3 + 5,
            '\n' | '\r' | '\t' => 0,
            c if (c as u32) < 32 => 3,
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "Date;Libellé\n14/03/2025;PRÉLÈVEMENT\n";

    fn utf16le(text: &str, bom: bool) -> Vec<u8> {
        let mut bytes = if bom { vec![0xFF, 0xFE] } else { Vec::new() };
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    #[test]
    fn utf8_with_and_without_bom() {
        assert_eq!(decode(TEXT.as_bytes()), (TEXT.to_string(), "UTF-8"));
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend(TEXT.as_bytes());
        assert_eq!(decode(&bom), (TEXT.to_string(), "UTF-8"));
    }

    #[test]
    fn windows_1252() {
        let (bytes, _, _) = WINDOWS_1252.encode(TEXT);
        assert_eq!(decode(&bytes), (TEXT.to_string(), "windows-1252"));
    }

    #[test]
    fn utf16() {
        assert_eq!(decode(&utf16le(TEXT, true)), (TEXT.to_string(), "UTF-16LE"));
        assert_eq!(
            decode(&utf16le(TEXT, false)),
            (TEXT.to_string(), "UTF-16LE")
        );
        // UTF-16BE needs its BOM: without it, UTF-16LE decodes it without error (as in Kotlin).
        let mut be = vec![0xFE, 0xFF];
        be.extend(TEXT.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(decode(&be), (TEXT.to_string(), "UTF-16BE"));
    }
}
