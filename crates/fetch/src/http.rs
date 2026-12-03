//! Shared HTTP helpers.

use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use paraige_core::Decimal;
use paraige_core::price_fetch::ApiKeys;

/// The HTTP client: 20 s timeout, generic User-Agent (no personal information).
pub fn agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("Paraige/", env!("CARGO_PKG_VERSION")))
        // Errors are read by `get` below, to give a clear message.
        .http_status_as_error(false)
        .build();
    ureq::Agent::new_with_config(config)
}

/// GET `url` of a JSON API and returns the body. `headers`: (name, value).
pub fn get(agent: &ureq::Agent, url: &str, headers: &[(&str, &str)]) -> anyhow::Result<String> {
    let mut request = agent.get(url).header("Accept", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = request
        .call()
        .map_err(|error| anyhow!("network error: {error}"))?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .read_to_string()
        .context("cannot read the response")?;
    match status {
        200..=299 => Ok(body),
        401 | 403 => Err(anyhow!("API key refused (HTTP {status})")),
        404 => Err(anyhow!("not found (HTTP 404): check the code")),
        429 => Err(anyhow!(
            "too many requests (HTTP 429): retried at the next update"
        )),
        _ => Err(anyhow!("HTTP {status}: {}", excerpt(&body))),
    }
}

/// GET (`body` None) or POST a web page for a script: no default `Accept`, the script's
/// headers only.
pub fn send(
    agent: &ureq::Agent,
    url: &str,
    body: Option<&str>,
    headers: &[(String, String)],
) -> anyhow::Result<String> {
    let result = match body {
        None => {
            let mut request = agent.get(url);
            for (name, value) in headers {
                request = request.header(name.as_str(), value.as_str());
            }
            request.call()
        }
        Some(body) => {
            let mut request = agent.post(url);
            for (name, value) in headers {
                request = request.header(name.as_str(), value.as_str());
            }
            request.send(body)
        }
    };
    let mut response = result.map_err(|error| anyhow!("network error: {error}"))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .read_to_string()
        .context("cannot read the response")?;
    match status {
        200..=299 => Ok(text),
        401 | 403 => Err(anyhow!(
            "access refused (HTTP {status}): the site may block automated requests"
        )),
        404 => Err(anyhow!("page not found (HTTP 404): check the code")),
        429 => Err(anyhow!("too many requests (HTTP 429)")),
        _ => Err(anyhow!("HTTP {status}: {}", excerpt(&text))),
    }
}

/// First 120 characters of a response, on one line.
fn excerpt(body: &str) -> String {
    let line: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(120).collect()
}

/// Replaces the API keys by "***" in an error message (they may appear in a URL).
pub fn without_keys(error: anyhow::Error, keys: &ApiKeys) -> anyhow::Error {
    let mut message = format!("{error:#}");
    for key in [&keys.eodhd, &keys.coingecko].into_iter().flatten() {
        if !key.is_empty() {
            message = message.replace(key.as_str(), "***");
        }
    }
    anyhow!(message)
}

/// A JSON number as a `Decimal`, without going through binary rounding errors: "706.01" stays
/// 706.01. Accepts "1.5e-7".
pub fn decimal(number: &serde_json::Number) -> anyhow::Result<Decimal> {
    let text = number.to_string();
    Decimal::from_str(&text)
        .or_else(|_| Decimal::from_scientific(&text))
        .with_context(|| format!("unreadable price: {text:?}"))
}

/// A number written by a human or a web page: "1 234,56 €", "2,345.67", "64321.12\n", "-3,5 %".
/// Spaces and symbols are ignored. With both `,` and `.`, the last one is the decimal separator;
/// with only one kind, it is the decimal separator unless it appears several times.
pub fn parse_number(text: &str) -> Option<Decimal> {
    let kept: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '-'))
        .collect();
    let decimal_separator = match (kept.rfind(','), kept.rfind('.')) {
        (Some(comma), Some(dot)) => Some(if comma > dot { ',' } else { '.' }),
        (Some(_), None) if kept.matches(',').count() == 1 => Some(','),
        (None, Some(_)) if kept.matches('.').count() == 1 => Some('.'),
        _ => None,
    };
    let normalized: String = kept
        .chars()
        .filter_map(|c| match c {
            ',' | '.' if Some(c) == decimal_separator => Some('.'),
            ',' | '.' => None,
            other => Some(other),
        })
        .collect();
    Decimal::from_str(&normalized).ok()
}

/// Percent-encodes a value for a URL path or query (codes are short: ISIN, ticker, symbol).
pub fn encode(value: &str) -> String {
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_removed_from_errors() {
        let keys = ApiKeys {
            eodhd: Some("SECRET42".to_string()),
            coingecko: None,
        };
        let error = without_keys(anyhow!("GET https://x/?api_token=SECRET42 failed"), &keys);
        assert_eq!(error.to_string(), "GET https://x/?api_token=*** failed");
    }

    #[test]
    fn decimals_and_encoding() {
        let number: serde_json::Number = serde_json::from_str("706.01").unwrap();
        assert_eq!(decimal(&number).unwrap().to_string(), "706.01");
        let small: serde_json::Number = serde_json::from_str("1.5e-7").unwrap();
        assert_eq!(decimal(&small).unwrap().to_string(), "0.00000015");
        assert_eq!(encode("MC.PA"), "MC.PA");
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn numbers_of_web_pages() {
        let parse = |text| parse_number(text).map(|value| value.to_string());
        assert_eq!(parse("1 234,56 €").as_deref(), Some("1234.56"));
        assert_eq!(parse("60\u{202f}682,44").as_deref(), Some("60682.44"));
        assert_eq!(parse("2,345.67").as_deref(), Some("2345.67"));
        assert_eq!(parse("660.00 €").as_deref(), Some("660.00"));
        assert_eq!(parse("64321.12\n").as_deref(), Some("64321.12"));
        assert_eq!(parse("1.234.567").as_deref(), Some("1234567"));
        assert_eq!(parse("-3,5 %").as_deref(), Some("-3.5"));
        assert_eq!(parse("n/a"), None);
    }
}
