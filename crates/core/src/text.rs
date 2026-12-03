//! Text helpers.

/// Key for case- and accent-insensitive "contains" searches: lower case, accents removed,
/// runs of spaces reduced to one, trimmed. "Café  de la GARE" -> "cafe de la gare".
pub fn search_key(text: &str) -> String {
    let mut key = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_whitespace() {
            // Only keep a space between two words: never at the start, never at the end.
            pending_space = !key.is_empty();
            continue;
        }
        if pending_space {
            key.push(' ');
            pending_space = false;
        }
        push_without_accent(&mut key, c);
    }
    key
}

/// Pushes `c` (already lower case) without its accent.
fn push_without_accent(key: &mut String, c: char) {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => key.push('a'),
        'ç' => key.push('c'),
        'è' | 'é' | 'ê' | 'ë' => key.push('e'),
        'ì' | 'í' | 'î' | 'ï' => key.push('i'),
        'ñ' => key.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => key.push('o'),
        'ù' | 'ú' | 'û' | 'ü' => key.push('u'),
        'ý' | 'ÿ' => key.push('y'),
        'œ' => key.push_str("oe"),
        'æ' => key.push_str("ae"),
        'ß' => key.push_str("ss"),
        other => key.push(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_key_folds_case_accents_and_spaces() {
        assert_eq!(search_key("Café  de la GARE"), "cafe de la gare");
        assert_eq!(search_key("PRÉLÈVEMENT\u{a0}EDF"), "prelevement edf");
        assert_eq!(search_key("  Œuvre  Ça\t"), "oeuvre ca");
        assert_eq!(search_key(""), "");
    }
}
