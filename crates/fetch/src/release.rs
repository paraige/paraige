//! api.github.com: the latest published release of Paraige, to tell the user when a newer
//! version is out. No API key; only Paraige's generic User-Agent is sent.

use anyhow::Context as _;
use serde::Deserialize;

use crate::http;

/// Repository the releases are published to (`release.sh`).
pub const REPOSITORY: &str = "paraige/paraige";

/// Page listing every release: where to send the user when the API cannot be read.
pub const RELEASES_PAGE: &str = "https://github.com/paraige/paraige/releases/latest";

/// The latest published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "0.2.0" (the tag without its "v").
    pub version: String,
    /// Its page on github.com: notes and packages.
    pub url: String,
}

/// The latest release (drafts and pre-releases are never "latest" on GitHub).
pub fn latest_release(agent: &ureq::Agent) -> anyhow::Result<Release> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases/latest");
    parse_release(&http::get(
        agent,
        &url,
        &[("X-GitHub-Api-Version", "2022-11-28")],
    )?)
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    html_url: Option<String>,
}

/// `{"tag_name":"v0.2.0","html_url":"https://github.com/…/releases/tag/v0.2.0",…}`.
fn parse_release(body: &str) -> anyhow::Result<Release> {
    let latest: Latest = serde_json::from_str(body).context("unexpected GitHub response")?;
    let version = latest.tag_name.trim().trim_start_matches('v').to_string();
    if paraige_core::version::parse(&version).is_none() {
        anyhow::bail!("unexpected release tag {:?}", latest.tag_name);
    }
    Ok(Release {
        version,
        url: latest
            .html_url
            .filter(|url| url.starts_with("https://github.com/"))
            .unwrap_or_else(|| RELEASES_PAGE.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_tag_and_the_page() {
        let body = r#"{"tag_name":"v0.2.0","name":"Paraige 0.2.0","draft":false,
            "html_url":"https://github.com/paraige/paraige/releases/tag/v0.2.0","assets":[]}"#;
        assert_eq!(
            parse_release(body).unwrap(),
            Release {
                version: "0.2.0".into(),
                url: "https://github.com/paraige/paraige/releases/tag/v0.2.0".into(),
            }
        );
    }

    #[test]
    fn falls_back_to_the_releases_page_and_rejects_odd_tags() {
        let release = parse_release(r#"{"tag_name":"0.3.1"}"#).unwrap();
        assert_eq!(release.version, "0.3.1");
        assert_eq!(release.url, RELEASES_PAGE);
        let elsewhere = r#"{"tag_name":"v1.0.0","html_url":"https://example.com/x"}"#;
        assert_eq!(parse_release(elsewhere).unwrap().url, RELEASES_PAGE);
        assert!(parse_release(r#"{"tag_name":"nightly"}"#).is_err());
        assert!(parse_release("not json").is_err());
    }

    #[test]
    #[ignore = "network: real request to api.github.com"]
    fn real_latest_release() {
        let release = latest_release(&http::agent()).unwrap();
        assert!(paraige_core::version::parse(&release.version).is_some());
    }
}
