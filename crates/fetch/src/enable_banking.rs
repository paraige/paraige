//! Enable Banking API client (RUST/27-enable-banking.md): `https://api.enablebanking.com`,
//! authenticated by a JWT (RS256) signed with the user's own application key. Blocking: call
//! from a background thread.
//!
//! Rules learned from other clients (fiche §4 bis): no `transaction_status` filter (broken in the
//! sandbox and at some banks: Paraige keeps the booked ones itself), no `date_to` (rejected by
//! some banks), the same parameters on every page, and a pagination that never moves forward is
//! an error rather than a partial history.

use std::fmt;

use anyhow::{Context as _, anyhow};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use paraige_core::enable_banking::{Aspsp, Balance, Session, SessionAccount, Transaction};
use paraige_core::{Date, Timestamp};
use serde::{Deserialize, Serialize};

pub const API: &str = "https://api.enablebanking.com";

/// Pages read at most for one account (10 to 100 transactions each).
const MAX_PAGES: usize = 500;

/// An error answered by the API: HTTP status and Enable Banking code (`EXPIRED_SESSION`,
/// `ASPSP_RATE_LIMIT_EXCEEDED`, `WRONG_TRANSACTIONS_PERIOD`…).
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (HTTP {}): {}", self.code, self.status, self.message)
    }
}

impl std::error::Error for ApiError {}

impl ApiError {
    /// The authorisation is over: the user must connect again.
    pub fn is_expired_session(&self) -> bool {
        matches!(
            self.code.as_str(),
            "EXPIRED_SESSION" | "CLOSED_SESSION" | "REVOKED_SESSION"
        )
    }
}

/// The Enable Banking code of an error, when it comes from the API.
pub fn error_code(error: &anyhow::Error) -> Option<String> {
    error.downcast_ref::<ApiError>().map(|e| e.code.clone())
}

/// `GET /application`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Application {
    #[serde(default)]
    pub name: String,
    /// "SANDBOX" or "PRODUCTION".
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub redirect_urls: Vec<String>,
}

#[derive(Serialize)]
struct Claims {
    iss: &'static str,
    aud: &'static str,
    iat: i64,
    exp: i64,
}

pub struct Client {
    agent: ureq::Agent,
    application_id: String,
    key: EncodingKey,
    base: String,
}

impl Client {
    /// `private_key_pem`: the content of the `.pem` file downloaded from the Control Panel.
    pub fn new(
        agent: ureq::Agent,
        application_id: &str,
        private_key_pem: &str,
    ) -> anyhow::Result<Client> {
        let key = EncodingKey::from_rsa_pem(private_key_pem.as_bytes())
            .context("the private key is not an RSA key in PEM format")?;
        Ok(Client {
            agent,
            application_id: application_id.trim().to_string(),
            key,
            base: API.to_string(),
        })
    }

    /// A JWT valid one hour.
    fn jwt(&self) -> anyhow::Result<String> {
        let now = Timestamp::now().as_second();
        let header = Header {
            kid: Some(self.application_id.clone()),
            ..Header::new(Algorithm::RS256)
        };
        let claims = Claims {
            iss: "enablebanking.com",
            aud: "api.enablebanking.com",
            iat: now,
            exp: now + 3600,
        };
        jsonwebtoken::encode(&header, &claims, &self.key).context("cannot sign the JWT")
    }

    fn call(&self, method: &str, path: &str, body: Option<&str>) -> anyhow::Result<String> {
        let url = format!("{}{path}", self.base);
        let auth = format!("Bearer {}", self.jwt()?);
        let result = match (method, body) {
            ("POST", Some(body)) => self
                .agent
                .post(&url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .send(body),
            ("DELETE", _) => self
                .agent
                .delete(&url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .call(),
            _ => self
                .agent
                .get(&url)
                .header("Authorization", &auth)
                .header("Accept", "application/json")
                .call(),
        };
        let mut response = result.map_err(|error| anyhow!("network error: {error}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .context("cannot read the response")?;
        if (200..300).contains(&status) {
            return Ok(text);
        }
        Err(api_error(status, &text).into())
    }

    fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> anyhow::Result<T> {
        let text = self.call("GET", path, None)?;
        serde_json::from_str(&text)
            .with_context(|| format!("unexpected answer to GET {}", path_only(path)))
    }

    pub fn application(&self) -> anyhow::Result<Application> {
        self.get_json("/application")
    }

    /// Banks of a country, for private customers.
    pub fn aspsps(&self, country: &str) -> anyhow::Result<Vec<Aspsp>> {
        #[derive(Deserialize)]
        struct Answer {
            aspsps: Vec<Aspsp>,
        }
        let answer: Answer = self.get_json(&format!(
            "/aspsps?country={}&psu_type=personal",
            country.trim().to_ascii_uppercase()
        ))?;
        Ok(answer.aspsps)
    }

    /// Starts an authorisation: returns the address to open in the browser.
    pub fn start_auth(
        &self,
        aspsp: &Aspsp,
        valid_until: Timestamp,
        redirect_url: &str,
        state: &str,
    ) -> anyhow::Result<String> {
        let body = serde_json::json!({
            "access": { "valid_until": valid_until.to_string() },
            "aspsp": { "name": aspsp.name, "country": aspsp.country },
            "state": state,
            "redirect_url": redirect_url,
            "psu_type": "personal",
        });
        let text = self.call("POST", "/auth", Some(&body.to_string()))?;
        #[derive(Deserialize)]
        struct Answer {
            url: String,
        }
        let answer: Answer =
            serde_json::from_str(&text).context("unexpected answer to POST /auth")?;
        Ok(answer.url)
    }

    /// Ends an authorisation with the code given back to the redirect address.
    pub fn create_session(&self, code: &str) -> anyhow::Result<Session> {
        let body = serde_json::json!({ "code": code });
        let text = self.call("POST", "/sessions", Some(&body.to_string()))?;
        serde_json::from_str(&text).context("unexpected answer to POST /sessions")
    }

    /// The accounts of an authorisation still valid (to link another account without asking
    /// the bank again): `GET /sessions/{id}`, then the details of each account.
    pub fn session_accounts(&self, session_id: &str) -> anyhow::Result<Vec<SessionAccount>> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(default)]
            accounts: Vec<String>,
        }
        let answer: Answer = self.get_json(&format!("/sessions/{session_id}"))?;
        answer
            .accounts
            .iter()
            .map(|uid| {
                let mut account: SessionAccount =
                    self.get_json(&format!("/accounts/{uid}/details"))?;
                account.uid = Some(uid.clone());
                Ok(account)
            })
            .collect()
    }

    /// Closes an authorisation (unlinking).
    pub fn delete_session(&self, session_id: &str) -> anyhow::Result<()> {
        self.call("DELETE", &format!("/sessions/{session_id}"), None)
            .map(|_| ())
    }

    pub fn balances(&self, account_uid: &str) -> anyhow::Result<Vec<Balance>> {
        #[derive(Deserialize)]
        struct Answer {
            balances: Vec<Balance>,
        }
        let answer: Answer = self.get_json(&format!("/accounts/{account_uid}/balances"))?;
        Ok(answer.balances)
    }

    /// Every transaction from `from` (`None`: the longest history the bank gives), all pages.
    pub fn transactions(
        &self,
        account_uid: &str,
        from: Option<Date>,
    ) -> anyhow::Result<Vec<Transaction>> {
        let base = match from {
            Some(from) => format!("/accounts/{account_uid}/transactions?date_from={from}"),
            None => format!("/accounts/{account_uid}/transactions?strategy=longest"),
        };
        let mut all = Vec::new();
        let mut key: Option<String> = None;
        let mut seen_keys: Vec<String> = Vec::new();
        for _ in 0..MAX_PAGES {
            let path = match &key {
                Some(key) => format!("{base}&continuation_key={}", encode(key)),
                None => base.clone(),
            };
            let page: Page = self.get_json(&path)?;
            all.extend(page.transactions);
            match page.continuation_key.filter(|k| !k.is_empty()) {
                None => return Ok(all),
                Some(next) if seen_keys.contains(&next) => {
                    // The same key again: the bank's pagination does not move forward.
                    return Err(anyhow!(
                        "the bank's pagination does not move forward: nothing imported"
                    ));
                }
                Some(next) => {
                    seen_keys.push(next.clone());
                    key = Some(next);
                }
            }
        }
        Err(anyhow!(
            "more than {MAX_PAGES} pages of transactions: nothing imported"
        ))
    }
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    transactions: Vec<Transaction>,
    #[serde(default)]
    continuation_key: Option<String>,
}

fn api_error(status: u16, body: &str) -> ApiError {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        message: Option<String>,
    }
    let parsed: Option<Answer> = serde_json::from_str(body).ok();
    let code = parsed
        .as_ref()
        .and_then(|a| a.error.clone())
        .unwrap_or_else(|| format!("HTTP_{status}"));
    let message = parsed
        .and_then(|a| a.message)
        .unwrap_or_else(|| body.chars().take(200).collect());
    ApiError {
        status,
        code,
        message,
    }
}

/// The path without its query (no key nor id in the messages).
fn path_only(path: &str) -> &str {
    path.split('?').next().unwrap_or(path)
}

/// Percent-encoding of a query value.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_errors() {
        let error = api_error(
            401,
            r#"{"code":401,"message":"Session is expired","error":"EXPIRED_SESSION","detail":null}"#,
        );
        assert_eq!(error.code, "EXPIRED_SESSION");
        assert!(error.is_expired_session());
        let error = api_error(502, "Bad gateway");
        assert_eq!(error.code, "HTTP_502");
        assert_eq!(error.message, "Bad gateway");
        let wrapped: anyhow::Error = error.into();
        assert_eq!(error_code(&wrapped).as_deref(), Some("HTTP_502"));
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("a b/c=d+"), "a%20b%2Fc%3Dd%2B");
    }

    /// `PARAIGE_EB_APP=<application id> PARAIGE_EB_KEY=<path of the .pem> cargo test -p
    /// paraige-fetch real_sandbox -- --ignored`: a sandbox application, never a real one.
    #[test]
    #[ignore = "network: the user's Enable Banking sandbox application"]
    fn real_sandbox() {
        let app = std::env::var("PARAIGE_EB_APP").unwrap();
        let pem = std::fs::read_to_string(std::env::var("PARAIGE_EB_KEY").unwrap()).unwrap();
        let client = Client::new(crate::agent(), &app, &pem).unwrap();
        let application = client.application().unwrap();
        assert_eq!(application.environment, "SANDBOX");
        assert!(application.active);
        let banks = client.aspsps("FR").unwrap();
        assert!(
            banks.iter().any(|bank| bank.name == "Mock ASPSP"),
            "{banks:?}"
        );
    }

    #[test]
    fn bad_key() {
        assert!(Client::new(crate::agent(), "app", "not a key").is_err());
    }
}
