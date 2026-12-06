//! Paths as shown to the user.

use std::path::Path;

/// `path` for display: under the home folder, `~/…` on macOS and Linux, as the documentation
/// writes it (shorter, and without the user name on a shared screenshot). Unchanged elsewhere
/// and on Windows, where `~` means nothing to most people.
pub fn shown(path: &Path) -> String {
    if cfg!(windows) {
        return path.display().to_string();
    }
    shown_under(path, dirs::home_dir().as_deref())
}

fn shown_under(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => {
            Path::new("~").join(rest).display().to_string()
        }
        _ => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_under_home_start_with_a_tilde() {
        let home = Path::new("/Users/camille");
        let db = Path::new("/Users/camille/Library/Application Support/Paraige/paraige.db");
        assert_eq!(
            shown_under(db, Some(home)),
            "~/Library/Application Support/Paraige/paraige.db"
        );
        // Elsewhere, or the home folder itself: unchanged.
        assert_eq!(
            shown_under(Path::new("/Volumes/USB/paraige.db"), Some(home)),
            "/Volumes/USB/paraige.db"
        );
        assert_eq!(
            shown_under(Path::new("/Users/camilleb/x.db"), Some(home)),
            "/Users/camilleb/x.db"
        );
        assert_eq!(shown_under(home, Some(home)), "/Users/camille");
        assert_eq!(shown_under(db, None), db.display().to_string());
    }
}
