//! Version numbers of Paraige's releases (`X.Y.Z`), to tell whether a newer one is out.

/// `"v1.2.3"` or `"1.2.3"` -> (1, 2, 3). Anything else (pre-release `1.2.3-beta`, `1.2`) -> None.
pub fn parse(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim();
    let text = text.strip_prefix('v').unwrap_or(text);
    let mut parts = text.split('.');
    let mut next = || -> Option<u64> {
        let part = parts.next()?;
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// `latest` is a newer version than `current`. False when either cannot be read.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse(latest), parse(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// This program's version, from `Cargo.toml`.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tags_and_plain_versions() {
        assert_eq!(parse("v0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse("1.12.3"), Some((1, 12, 3)));
        assert_eq!(parse(" v2.0.10 "), Some((2, 0, 10)));
        assert_eq!(parse("1.2"), None);
        assert_eq!(parse("1.2.3.4"), None);
        assert_eq!(parse("1.2.3-beta"), None);
        assert_eq!(parse("v"), None);
        assert_eq!(parse("1..3"), None);
    }

    #[test]
    fn compares_numbers_not_text() {
        assert!(is_newer("v0.1.1", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
        assert!(!is_newer("1.0.0-rc1", "0.1.0"));
    }
}
