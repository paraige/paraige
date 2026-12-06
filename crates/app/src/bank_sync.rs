//! Enable Banking (RUST/27-enable-banking.md): linking a bank and its accounts, synchronising.
//! The network calls run in the background; writes go through `run_write_then`, then the
//! snapshot is reloaded as for any import.
//!
//! Linking, from an account's page (`open_link_sheet`):
//! 1. the Paraige bank needs its Enable Banking bank (chosen once, preselected for the usual
//!    banks);
//! 2. without a valid authorisation: a server on this computer waits for the bank's answer
//!    (the redirect address of the application), the browser opens the bank's page;
//! 3. each account of the authorisation is linked to a Paraige account of the bank, or ignored;
//! 4. the linked accounts are synchronised at once (the long history is only given in the hour
//!    after the authorisation).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Global, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div,
};
use paraige_core::enable_banking::{
    Aspsp, EbBank, EbLink, SessionAccount, find_link, known_aspsp, sync_from, to_statement,
};
use paraige_core::format;
use paraige_core::ids::{AccountId, BankId};
use paraige_core::import::{BalanceGap, balance_gap, plan_bank_statement};
use paraige_core::model::{BalancePoint, BalanceSource, NewImportBatch, NewTx};
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, Money, Timestamp, dates};
use paraige_fetch::enable_banking::{ApiError, Client, error_code};
use paraige_store::enable_banking::SyncRecord;
use paraige_store::local_config::{self, EbCredentials};

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::pages::open_sheet;
use crate::ui::feedback;
use crate::ui::forms::{self, Choice, ChoiceSelect};

/// How long the bank's answer is waited for (authentication on the phone, then copying the
/// address in production).
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(600);

/// Countries offered for the choice of the Enable Banking bank.
const COUNTRIES: [&str; 12] = [
    "FR", "LU", "BE", "DE", "ES", "IT", "NL", "PT", "AT", "FI", "IE", "SE",
];

/// The application's identifier and key, from `local.json` (None: not configured).
pub fn credentials() -> Option<EbCredentials> {
    let path = local_config::default_path().ok()?;
    local_config::load(&path)
        .ok()?
        .enable_banking
        .filter(|c| !c.application_id.trim().is_empty() && !c.private_key_pem.trim().is_empty())
}

fn client(credentials: &EbCredentials) -> anyhow::Result<Client> {
    Client::new(
        paraige_fetch::agent(),
        &credentials.application_id,
        &credentials.private_key_pem,
    )
}

/// A synchronisation is running (buttons disabled).
#[derive(Default)]
pub struct SyncState {
    pub running: bool,
}

impl Global for SyncState {}

pub fn is_running(cx: &App) -> bool {
    cx.try_global::<SyncState>().is_some_and(|s| s.running)
}

/// Linked accounts whose bank has a valid authorisation: what "Synchroniser tout" reads.
pub fn syncable_accounts(s: &Snapshot) -> Vec<AccountId> {
    let now = Timestamp::now();
    s.eb_links
        .iter()
        .filter(|link| link.account_uid.is_some())
        .filter(|link| {
            s.account(link.account_id)
                .and_then(|account| account.bank_id)
                .and_then(|bank| s.eb_bank(bank))
                .is_some_and(|bank| bank.is_authorised(now))
        })
        .map(|link| link.account_id)
        .collect()
}

/// "Application sandbox « bonum-sandbox », active ; adresse de retour déclarée."
pub fn test_application(
    cx: &mut App,
    on_done: impl FnOnce(Result<String, String>, &mut App) + 'static,
) {
    let Some(credentials) = credentials() else {
        on_done(Err(tr("bank_sync.not_configured").to_string()), cx);
        return;
    };
    let redirect = app_state::settings(cx).eb_redirect_url.clone();
    let task = cx.background_executor().spawn(async move {
        let application = client(&credentials)
            .and_then(|client| client.application())
            .map_err(|error| format!("{error:#}"))?;
        let environment = if application.environment == "SANDBOX" {
            tr("bank_sync.sandbox")
        } else {
            tr("bank_sync.production")
        };
        let state = if application.active {
            tr("bank_sync.active")
        } else {
            tr("bank_sync.inactive")
        };
        let redirect_ok = application.redirect_urls.contains(&redirect);
        let redirect_text = if redirect_ok {
            tr("bank_sync.redirect_ok").to_string()
        } else {
            rust_i18n::t!(
                "bank_sync.redirect_missing",
                urls = application.redirect_urls.join(", ")
            )
            .into_owned()
        };
        Ok(format!(
            "{environment} « {} » — {state}. {redirect_text}",
            application.name
        ))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| on_done(result, cx));
    })
    .detach();
}

// --- Local server for the bank's answer -----------------------------------------------------

/// Return address of the production applications: Enable Banking requires HTTPS there, and
/// accepts `https://localhost`.
pub const PRODUCTION_REDIRECT_URL: &str = paraige_core::settings::EB_DEFAULT_REDIRECT_URL;

/// Where the applications are created and their return addresses declared.
pub const CONTROL_PANEL_URL: &str = "https://enablebanking.com/cp/applications";

/// A return address Paraige can work with: on this computer, `http://` (listened to) or
/// `https://` (pasted). Any other would send the code to someone else's site.
fn usable_redirect(url: &str) -> bool {
    if url.starts_with("http://") {
        return local_address(url).is_ok();
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host);
    matches!(host, "localhost" | "127.0.0.1")
}

/// The local server for the bank's answer. An `http://localhost` return address (sandbox) is
/// listened to: the browser comes back by itself. With an HTTPS one (production), the browser
/// cannot reach Paraige (no certificate for localhost): it shows an error page whose address
/// holds the code, and the user pastes that address into Paraige. Nothing else is involved
/// (no page or server of a third party). None: manual return.
fn listen(redirect_url: &str) -> anyhow::Result<Option<TcpListener>> {
    if !redirect_url.starts_with("http://") {
        return Ok(None);
    }
    let (host, port) = local_address(redirect_url)?;
    let listener = TcpListener::bind((host.as_str(), port))
        .with_context(|| format!("cannot listen on {host}:{port} (port already used?)"))?;
    Ok(Some(listener))
}

/// Host and port of an `http://host:port/path` address.
fn local_address(redirect_url: &str) -> anyhow::Result<(String, u16)> {
    let rest = redirect_url.strip_prefix("http://").ok_or_else(|| {
        anyhow!("the redirect address must start with http:// to be received by Paraige")
    })?;
    let authority = rest.split('/').next().unwrap_or("");
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().context("invalid port")?),
        None => (authority, 80),
    };
    let host = match host {
        "localhost" | "" => "127.0.0.1",
        other => other,
    };
    if host != "127.0.0.1" {
        bail!("the redirect address must be on this computer (localhost or 127.0.0.1)");
    }
    Ok((host.to_string(), port))
}

/// `%XX` and `+` decoded.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The parameters of the request line "GET /path?a=1&b=2 HTTP/1.1".
fn query_params(request: &str) -> Vec<(String, String)> {
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("");
    let query = target.split_once('?').map_or("", |(_, query)| query);
    parse_query(query)
}

/// "a=1&b=x%20y" decoded.
fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => (percent_decode(key), percent_decode(value)),
            None => (percent_decode(pair), String::new()),
        })
        .collect()
}

/// The code of an address pasted by the user (the page the bank went back to), checked
/// against `state`. A bare code is accepted too. Err: the message key.
fn pasted_code(text: &str, state: &str) -> Result<String, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("bank_sync.paste_empty");
    }
    if !text.contains('=') {
        return Ok(text.to_string());
    }
    let query = text.split_once('?').map_or(text, |(_, query)| query);
    let query = query.split('#').next().unwrap_or("");
    let params = parse_query(query);
    let get = |name: &str| {
        params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if get("error").is_some() {
        return Err("bank_sync.paste_refused");
    }
    if get("state").is_some_and(|pasted| pasted != state) {
        return Err("bank_sync.paste_other_state");
    }
    get("code")
        .filter(|code| !code.is_empty())
        .map(str::to_string)
        .ok_or("bank_sync.paste_no_code")
}

const ANSWER_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Paraige</title>\
<body style=\"font-family:-apple-system,sans-serif;text-align:center;margin-top:20vh\">\
<h2>Paraige</h2><p>Vous pouvez revenir dans Paraige.</p>\
<p style=\"color:#888\">You can go back to Paraige.</p></body>";

/// Waits for the bank's answer on the local server (if any), or for a code pasted by the user
/// (`pasted`): the authorisation code. Stops after `CALLBACK_TIMEOUT` or when `cancel` is set.
/// Other requests (favicon…) are answered 404.
fn wait_for_code(
    listener: Option<TcpListener>,
    state: &str,
    cancel: &AtomicBool,
    pasted: &Mutex<Option<String>>,
) -> anyhow::Result<String> {
    if let Some(listener) = &listener {
        listener.set_nonblocking(true)?;
    }
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        if let Some(code) = pasted.lock().ok().and_then(|mut slot| slot.take()) {
            return Ok(code);
        }
        if Instant::now() > deadline {
            bail!("no answer from the bank within 10 minutes");
        }
        let Some(listener) = &listener else {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        };
        let (mut stream, _) = match listener.accept() {
            Ok(connection) => connection,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut buffer = [0u8; 8192];
        let read = stream.read(&mut buffer).unwrap_or(0);
        let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
        let params = query_params(&request);
        let get = |name: &str| {
            params
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let (code, error) = (get("code"), get("error"));
        if code.is_none() && error.is_none() {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        }
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ANSWER_PAGE}",
            ANSWER_PAGE.len()
        );
        let _ = stream.write_all(response.as_bytes());
        if let Some(error) = error {
            let detail = get("error_description").unwrap_or_default();
            bail!("the bank refused the authorisation: {error} {detail}");
        }
        if get("state").as_deref() != Some(state) {
            bail!("unexpected answer (state does not match): try again");
        }
        return code.ok_or_else(|| anyhow!("no code"));
    }
}

fn random_state() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u128(Timestamp::now().as_nanosecond() as u128);
    format!("{:016x}", hasher.finish())
}

// --- Link sheet ------------------------------------------------------------------------------

enum Step {
    /// Loading the banks of a country, or choosing among them.
    ChooseBank {
        country: ChoiceSelect,
        aspsp: Option<ChoiceSelect>,
        aspsps: Vec<Aspsp>,
        loading: bool,
    },
    /// The browser is open on the bank's page.
    Waiting {
        url: String,
        /// Production: the address shown by the browser has to be pasted (no local server).
        manual: bool,
        /// A pasted address was refused (message).
        paste_error: Option<SharedString>,
    },
    /// Loading the accounts of a valid authorisation.
    LoadingAccounts,
    /// One select per account of the authorisation.
    Associate {
        accounts: Vec<SessionAccount>,
        selects: Vec<ChoiceSelect>,
        error: Option<SharedString>,
    },
    /// The return address set in Paraige is not one of the application's
    /// (`REDIRECT_URI_NOT_ALLOWED`).
    RedirectRefused {
        configured: String,
        /// The application's addresses, when they could be read.
        declared: Option<Vec<String>>,
    },
    Failed(SharedString),
}

pub struct LinkSheet {
    account_id: AccountId,
    bank_id: BankId,
    step: Step,
    cancel: Arc<AtomicBool>,
    /// Session of the authorisation being linked.
    session: Option<(String, Timestamp)>,
    /// The Enable Banking bank being authorised (its row may not be in the snapshot yet).
    aspsp: Option<Aspsp>,
    /// Address pasted when the browser does not come back to Paraige by itself.
    paste: Entity<InputState>,
    /// `state` of the authorisation in progress, and where a pasted code is handed over.
    expected_state: String,
    pasted: Arc<Mutex<Option<String>>>,
}

/// Opens the sheet that links the account (and the other accounts of its bank) to Enable
/// Banking. `renew`: asks the bank for a new authorisation even if the current one is valid
/// (renewal before it ends).
pub fn open_link_sheet(account_id: AccountId, renew: bool, window: &mut Window, cx: &mut App) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let Some(bank_id) = snapshot.account(account_id).and_then(|a| a.bank_id) else {
        feedback::notify_error(cx, tr("bank_sync.no_bank"));
        return;
    };
    if credentials().is_none() {
        feedback::notify_error(cx, tr("bank_sync.not_configured"));
        return;
    }
    let sheet = cx.new(|cx| LinkSheet::new(account_id, bank_id, renew, window, cx));
    open_sheet(tr("bank_sync.link_title"), sheet, window, cx);
}

impl LinkSheet {
    fn new(
        account_id: AccountId,
        bank_id: BankId,
        renew: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut sheet = LinkSheet {
            account_id,
            bank_id,
            step: Step::Failed("".into()),
            cancel: Arc::new(AtomicBool::new(false)),
            session: None,
            aspsp: None,
            paste: cx.new(|cx| {
                let redirect = app_state::settings(cx).eb_redirect_url.clone();
                InputState::new(window, cx).placeholder(format!("{redirect}?code=…&state=…"))
            }),
            expected_state: String::new(),
            pasted: Arc::new(Mutex::new(None)),
        };
        let now = Timestamp::now();
        match snapshot.eb_bank(bank_id) {
            Some(bank) if bank.is_authorised(now) && !renew => {
                sheet.session = bank.session_id.clone().zip(bank.valid_until);
                sheet.load_session_accounts(cx);
            }
            Some(_) => sheet.authorise_again(cx),
            None => {
                let country = snapshot
                    .bank(bank_id)
                    .and_then(|bank| bank.country_code.clone())
                    .unwrap_or_else(|| "FR".to_string());
                sheet.choose_bank(&country, window, cx);
            }
        }
        sheet
    }

    fn choose_bank(&mut self, country: &str, window: &mut Window, cx: &mut Context<Self>) {
        let choices: Vec<Choice> = COUNTRIES
            .iter()
            .enumerate()
            .map(|(index, code)| Choice::new(*code, Some(index as i64)))
            .collect();
        let index = COUNTRIES.iter().position(|c| *c == country).unwrap_or(0);
        let select = forms::choice_select(choices, Some(Some(index as i64)), window, cx);
        cx.subscribe_in(
            &select,
            window,
            |this, _, event: &gpui_kit::component::select::SelectEvent<Vec<Choice>>, _, cx| {
                if let gpui_kit::component::select::SelectEvent::Confirm(Some(Some(index))) = event
                {
                    let code = COUNTRIES[*index as usize];
                    this.load_banks(code, cx);
                }
            },
        )
        .detach();
        self.step = Step::ChooseBank {
            country: select,
            aspsp: None,
            aspsps: Vec::new(),
            loading: true,
        };
        self.load_banks(COUNTRIES[index], cx);
    }

    fn load_banks(&mut self, country: &str, cx: &mut Context<Self>) {
        if let Step::ChooseBank { loading, aspsp, .. } = &mut self.step {
            *loading = true;
            *aspsp = None;
        }
        let Some(credentials) = credentials() else {
            return;
        };
        let country = country.to_string();
        let task = cx
            .background_executor()
            .spawn(async move { client(&credentials)?.aspsps(&country) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(list) => this.banks_loaded(list, cx),
                    Err(error) => this.step = Step::Failed(format!("{error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn banks_loaded(&mut self, list: Vec<Aspsp>, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let bank_name = snapshot
            .bank(self.bank_id)
            .map(|bank| bank.name.clone())
            .unwrap_or_default();
        let preselected = known_aspsp(&bank_name, &list)
            .and_then(|found| list.iter().position(|a| a == found))
            .map(|index| Some(index as i64));
        let Some(window) = cx.windows().first().copied() else {
            return;
        };
        let choices: Vec<Choice> = list
            .iter()
            .enumerate()
            .map(|(index, aspsp)| Choice::new(aspsp.name.clone(), Some(index as i64)))
            .collect();
        let select = window
            .update(cx, |_, window, cx| {
                forms::choice_select(choices, preselected, window, cx)
            })
            .ok();
        if let Step::ChooseBank {
            aspsp,
            aspsps,
            loading,
            ..
        } = &mut self.step
        {
            *aspsp = select;
            *aspsps = list;
            *loading = false;
        }
    }

    /// The Enable Banking bank chosen: saved on the Paraige bank, then the authorisation.
    fn confirm_bank(&mut self, cx: &mut Context<Self>) {
        let Step::ChooseBank {
            aspsp: Some(select),
            aspsps,
            ..
        } = &self.step
        else {
            return;
        };
        let Some(Some(index)) = forms::selected_value(select, cx) else {
            return;
        };
        let Some(aspsp) = aspsps.get(index as usize).cloned() else {
            return;
        };
        let bank = EbBank {
            bank_id: self.bank_id,
            aspsp_name: aspsp.name.clone(),
            aspsp_country: aspsp.country.clone(),
            session_id: None,
            valid_until: None,
        };
        app_state::run_write(cx, tr("admin.save_failed"), move |db| {
            db.write(|conn| paraige_store::enable_banking::save_bank(conn, &bank))
        });
        self.authorise(aspsp, cx);
    }

    /// Local server, `POST /auth`, browser; then `POST /sessions` with the code.
    fn authorise(&mut self, aspsp: Aspsp, cx: &mut Context<Self>) {
        let Some(credentials) = credentials() else {
            return;
        };
        let redirect = app_state::settings(cx).eb_redirect_url.clone();
        let state = random_state();
        let manual = !redirect.starts_with("http://");
        let listener = match listen(&redirect) {
            Ok(listener) => listener,
            Err(error) => {
                self.step = Step::Failed(format!("{error:#}").into());
                cx.notify();
                return;
            }
        };
        self.aspsp = Some(aspsp.clone());
        self.expected_state = state.clone();
        self.pasted = Arc::new(Mutex::new(None));
        let pasted = self.pasted.clone();
        let days = aspsp
            .maximum_consent_validity
            .map_or(90, |seconds| seconds / 86_400)
            .clamp(1, 180);
        let valid_until = Timestamp::now()
            .checked_add(jiff::SignedDuration::from_hours(24 * days))
            .unwrap_or(Timestamp::now());
        let cancel = self.cancel.clone();
        // Ok(Err(declared)): the return address is refused, with the application's addresses.
        let start = {
            let (credentials, redirect, state) =
                (credentials.clone(), redirect.clone(), state.clone());
            cx.background_executor().spawn(async move {
                let client = client(&credentials)?;
                match client.start_auth(&aspsp, valid_until, &redirect, &state) {
                    Ok(url) => Ok(Ok(url)),
                    Err(error)
                        if error_code(&error).as_deref() == Some("REDIRECT_URI_NOT_ALLOWED") =>
                    {
                        Ok(Err(client.application().ok().map(|a| a.redirect_urls)))
                    }
                    Err(error) => Err(error),
                }
            })
        };
        let configured = redirect.clone();
        cx.spawn(async move |this, cx| {
            let url = match start.await {
                Ok(Ok(url)) => url,
                Ok(Err(declared)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.step = Step::RedirectRefused {
                            configured,
                            declared,
                        };
                        cx.notify();
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.step = Step::Failed(format!("{error:#}").into());
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                cx.open_url(&url);
                this.step = Step::Waiting {
                    url: url.clone(),
                    manual,
                    paste_error: None,
                };
                cx.notify();
            });
            let session = cx
                .background_executor()
                .spawn(async move {
                    let code = wait_for_code(listener, &state, &cancel, &pasted)?;
                    client(&credentials)?.create_session(&code)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match session {
                    Ok(session) => {
                        let valid_until = session
                            .access
                            .valid_until
                            .parse::<Timestamp>()
                            .unwrap_or(valid_until);
                        this.session = Some((session.session_id.clone(), valid_until));
                        this.associate(session.accounts, cx);
                    }
                    Err(error) if this.cancel.load(Ordering::Relaxed) => {
                        log::info!("authorisation cancelled: {error:#}");
                    }
                    Err(error) => this.step = Step::Failed(format!("{error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
        self.step = Step::Waiting {
            url: String::new(),
            manual,
            paste_error: None,
        };
        cx.notify();
    }

    /// One of the application's return addresses becomes Paraige's, and the authorisation
    /// starts again with it.
    fn use_redirect(&mut self, url: String, cx: &mut Context<Self>) {
        let mut settings = app_state::settings(cx).clone();
        settings.eb_redirect_url = url;
        app_state::save_settings(settings, cx);
        if let Some(aspsp) = self.aspsp.clone() {
            self.authorise(aspsp, cx);
        }
    }

    /// The address pasted: its code goes to the waiting task.
    fn submit_paste(&mut self, cx: &mut Context<Self>) {
        let text = self.paste.read(cx).value().to_string();
        let result = pasted_code(&text, &self.expected_state);
        if let Step::Waiting { paste_error, .. } = &mut self.step {
            match result {
                Ok(code) => {
                    *paste_error = None;
                    if let Ok(mut slot) = self.pasted.lock() {
                        *slot = Some(code);
                    }
                }
                Err(key) => *paste_error = Some(tr(key)),
            }
        }
        cx.notify();
    }

    /// A new authorisation from the bank already chosen: renewal, or accounts not given by the
    /// current authorisation. The accounts already linked find their link again by their
    /// identification hash; the previous authorisation is closed once the new one is saved.
    fn authorise_again(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let aspsp = snapshot
            .eb_bank(self.bank_id)
            .map(|bank| Aspsp {
                name: bank.aspsp_name.clone(),
                country: bank.aspsp_country.clone(),
                maximum_consent_validity: None,
            })
            .or_else(|| self.aspsp.clone());
        match aspsp {
            Some(aspsp) => self.authorise(aspsp, cx),
            None => {
                self.step = Step::Failed(tr("bank_sync.bank_missing"));
                cx.notify();
            }
        }
    }

    fn load_session_accounts(&mut self, cx: &mut Context<Self>) {
        let (Some(credentials), Some((session_id, _))) = (credentials(), self.session.clone())
        else {
            return;
        };
        self.step = Step::LoadingAccounts;
        let task = cx
            .background_executor()
            .spawn(async move { client(&credentials)?.session_accounts(&session_id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(accounts) => this.associate(accounts, cx),
                    Err(error) => this.step = Step::Failed(format!("{error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One select per account: a Paraige account of the bank, or "Ignorer". Preselected: the
    /// account already linked, the same IBAN, otherwise the account the sheet was opened from.
    fn associate(&mut self, accounts: Vec<SessionAccount>, cx: &mut Context<Self>) {
        // In restricted production, only the accounts linked in the Control Panel are given.
        if accounts.is_empty() {
            self.step = Step::Failed(tr("bank_sync.no_accounts"));
            return;
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        let today = dates::today();
        let bank_accounts: Vec<&paraige_core::model::Account> = snapshot
            .accounts
            .iter()
            .filter(|a| a.bank_id == Some(self.bank_id) && a.is_open_at(today))
            .collect();
        let mut choices = vec![Choice::new(tr("bank_sync.ignore"), None)];
        choices.extend(
            bank_accounts
                .iter()
                .map(|a| Choice::new(snapshot.account_label(a.id), Some(a.id))),
        );
        let digits = |text: &str| -> String {
            text.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect()
        };
        let mut used: Vec<AccountId> = Vec::new();
        let mut preselected: Vec<Option<AccountId>> = accounts
            .iter()
            .map(|account| {
                let found = find_link(&snapshot.eb_links, account)
                    .map(|link| link.account_id)
                    .or_else(|| {
                        let iban = digits(account.iban()?);
                        bank_accounts
                            .iter()
                            .find(|a| a.iban.as_deref().is_some_and(|i| digits(i) == iban))
                            .map(|a| a.id)
                    })
                    .filter(|id| !used.contains(id));
                used.extend(found);
                found
            })
            .collect();
        // The account the sheet was opened from, on the first account left free.
        if !used.contains(&self.account_id)
            && let Some(slot) = preselected.iter_mut().find(|slot| slot.is_none())
        {
            *slot = Some(self.account_id);
        }
        let Some(window) = cx.windows().first().copied() else {
            return;
        };
        let selects: Vec<ChoiceSelect> = preselected
            .iter()
            .map(|selected| {
                let choices = choices.clone();
                let selected = Some(*selected);
                window
                    .update(cx, |_, window, cx| {
                        forms::choice_select(choices, selected, window, cx)
                    })
                    .expect("window")
            })
            .collect();
        self.step = Step::Associate {
            accounts,
            selects,
            error: None,
        };
    }

    fn confirm_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Associate {
            accounts,
            selects,
            error,
        } = &mut self.step
        else {
            return;
        };
        let Some((session_id, valid_until)) = self.session.clone() else {
            return;
        };
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut links: Vec<EbLink> = Vec::new();
        let mut ignored: Vec<String> = Vec::new();
        for (account, select) in accounts.iter().zip(selects.iter()) {
            let Some(key) = account.key() else {
                continue;
            };
            match forms::selected_value(select, cx).flatten() {
                Some(account_id) => {
                    if links.iter().any(|l| l.account_id == account_id) {
                        *error = Some(tr("bank_sync.same_account_twice"));
                        cx.notify();
                        return;
                    }
                    let existing = snapshot.eb_link(account_id);
                    links.push(EbLink {
                        account_id,
                        identification_hash: key,
                        account_uid: account.uid.clone(),
                        trust_ids: existing.is_none_or(|l| l.trust_ids),
                        last_sync: existing.and_then(|l| l.last_sync),
                        synced_until: existing.and_then(|l| l.synced_until),
                    });
                }
                None => ignored.push(key),
            }
        }
        let eb_bank = snapshot.eb_bank(self.bank_id).cloned().or_else(|| {
            self.aspsp.as_ref().map(|aspsp| EbBank {
                bank_id: self.bank_id,
                aspsp_name: aspsp.name.clone(),
                aspsp_country: aspsp.country.clone(),
                session_id: None,
                valid_until: None,
            })
        });
        let Some(eb_bank) = eb_bank else {
            *error = Some(tr("bank_sync.bank_missing"));
            cx.notify();
            return;
        };
        let bank = EbBank {
            session_id: Some(session_id),
            valid_until: Some(valid_until),
            ..eb_bank
        };
        let linked: Vec<AccountId> = links.iter().map(|l| l.account_id).collect();
        // A new authorisation replaces the previous one: closed at Enable Banking once saved.
        let previous = snapshot
            .eb_bank(self.bank_id)
            .and_then(|b| b.session_id.clone())
            .filter(|previous| Some(previous) != bank.session_id.as_ref());
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| {
                    paraige_store::enable_banking::save_authorisation(conn, &bank, &links, &ignored)
                })
            },
            move |_, cx| {
                if let Some(previous) = previous {
                    close_session(previous, cx);
                }
                // Synchronised once the new links are in the snapshot.
                sync_after_reload(linked, cx);
            },
        );
        window.close_sheet(cx);
    }
}

impl Render for LinkSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let snapshot = app_state::data(cx).snapshot.clone();
        let bank_name = snapshot
            .bank(self.bank_id)
            .map(|bank| bank.name.clone())
            .unwrap_or_default();
        let note = |text: SharedString| div().text_sm().text_color(muted).child(text);
        let body = match &self.step {
            Step::ChooseBank {
                country,
                aspsp,
                loading,
                ..
            } => {
                let mut body = v_flex()
                    .gap_3()
                    .child(note(
                        rust_i18n::t!("bank_sync.choose_bank_help", bank = bank_name.clone())
                            .into_owned()
                            .into(),
                    ))
                    .child(div().text_sm().child(tr("bank_sync.country")))
                    .child(div().w(gpui_kit::px(120.)).child(Select::new(country)));
                body = match aspsp {
                    Some(select) => body
                        .child(div().text_sm().child(tr("bank_sync.eb_bank")))
                        .child(Select::new(select))
                        .child(
                            h_flex().child(
                                Button::new("eb-confirm-bank")
                                    .label(tr("bank_sync.connect"))
                                    .icon(IconName::ExternalLink)
                                    .primary()
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm_bank(cx))),
                            ),
                        ),
                    None if *loading => body.child(note(tr("bank_sync.loading_banks"))),
                    None => body,
                };
                body
            }
            Step::Waiting {
                url,
                manual,
                paste_error,
            } => {
                let url = url.clone();
                let manual = *manual;
                let paste_error = paste_error.clone();
                let mut paste_button = Button::new("eb-paste")
                    .label(tr("bank_sync.paste_submit"))
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.submit_paste(cx)));
                if manual {
                    paste_button = paste_button.primary();
                }
                let paste_row = h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.paste).small()))
                    .child(paste_button);
                let actions = h_flex()
                    .gap_2()
                    .child(
                        Button::new("eb-reopen")
                            .label(tr("bank_sync.reopen"))
                            .icon(IconName::ExternalLink)
                            .small()
                            .disabled(url.is_empty())
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                    .child(
                        Button::new("eb-cancel")
                            .label(tr("common.cancel"))
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel.store(true, Ordering::Relaxed);
                                window.close_sheet(cx);
                            })),
                    );
                let error = paste_error
                    .map(|error| div().text_sm().text_color(cx.theme().danger).child(error));
                let body = v_flex()
                    .gap_3()
                    .child(div().text_sm().child(tr("bank_sync.waiting")));
                if manual {
                    // Production: the browser cannot come back to Paraige by itself.
                    body.child(
                        v_flex()
                            .gap_1()
                            .p_3()
                            .rounded_md()
                            .bg(cx.theme().warning.opacity(0.10))
                            .text_sm()
                            .child(tr("bank_sync.manual_1"))
                            .child(tr("bank_sync.manual_2"))
                            .child(tr("bank_sync.manual_3")),
                    )
                    .child(paste_row)
                    .children(error)
                    .child(actions)
                } else {
                    // Sandbox: pasting stays possible if the browser does not come back.
                    body.child(note(tr("bank_sync.waiting_help")))
                        .child(actions)
                        .child(note(tr("bank_sync.paste_help")))
                        .child(paste_row)
                        .children(error)
                }
            }
            Step::LoadingAccounts => v_flex().child(note(tr("bank_sync.loading_accounts"))),
            Step::Associate {
                accounts,
                selects,
                error,
            } => {
                let mut body = v_flex().gap_3().child(note(tr("bank_sync.associate_help")));
                for (account, select) in accounts.iter().zip(selects) {
                    body = body.child(
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().child(account.label()))
                            .child(Select::new(select)),
                    );
                }
                if let Some(error) = error {
                    body = body.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(error.clone()),
                    );
                }
                body.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("eb-confirm-links")
                                .label(tr("bank_sync.link_and_sync"))
                                .primary()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_links(window, cx)
                                })),
                        )
                        .child(
                            Button::new("eb-more-accounts")
                                .label(tr("bank_sync.more_accounts"))
                                .icon(IconName::ExternalLink)
                                .on_click(cx.listener(|this, _, _, cx| this.authorise_again(cx))),
                        ),
                )
                .child(note(tr("bank_sync.more_accounts_help")))
            }
            Step::RedirectRefused {
                configured,
                declared,
            } => {
                let declared_text: Option<SharedString> = match declared {
                    Some(urls) if !urls.is_empty() => Some(
                        rust_i18n::t!("bank_sync.redirect_declared", urls = urls.join("  ·  "))
                            .into_owned()
                            .into(),
                    ),
                    Some(_) => Some(tr("bank_sync.redirect_none_declared")),
                    None => None,
                };
                let usable: Vec<String> = declared
                    .iter()
                    .flatten()
                    .filter(|url| usable_redirect(url))
                    .cloned()
                    .collect();
                v_flex()
                    .gap_3()
                    .child(div().text_sm().text_color(cx.theme().danger).child(
                        rust_i18n::t!("bank_sync.redirect_refused", url = configured).into_owned(),
                    ))
                    .children(declared_text.map(|text| div().text_sm().child(text)))
                    .child(note(tr("bank_sync.redirect_refused_help")))
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .children(usable.into_iter().enumerate().map(|(index, url)| {
                                let label = rust_i18n::t!("bank_sync.redirect_use", url = &url)
                                    .into_owned();
                                Button::new(("eb-use-redirect", index))
                                    .label(label)
                                    .primary()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.use_redirect(url.clone(), cx)
                                    }))
                            }))
                            .child(
                                Button::new("eb-open-control-panel")
                                    .label(tr("bank_sync.open_control_panel"))
                                    .icon(IconName::ExternalLink)
                                    .on_click(|_, _, cx| cx.open_url(CONTROL_PANEL_URL)),
                            ),
                    )
            }
            Step::Failed(message) => v_flex().gap_3().child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(message.clone()),
            ),
        };
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .child(rust_i18n::t!("bank_sync.link_intro", bank = bank_name).into_owned()),
            )
            .child(body)
            .child(note(tr("bank_sync.privacy")))
    }
}

// --- Synchronisation -------------------------------------------------------------------------

/// What was read for one account, ready to write.
struct Planned {
    txs: Vec<NewTx>,
    balance: Option<(Date, Money)>,
    probable: usize,
    rejected: usize,
    synced_until: Option<Date>,
    /// The bank's balance compared with the transactions (informative only).
    gap: Option<BalanceGap>,
}

/// Account, its new transactions, its balance.
type Write = (AccountId, Vec<NewTx>, Option<(Date, Money)>);

struct Outcome {
    account_id: AccountId,
    bank_id: Option<BankId>,
    result: Result<Planned, anyhow::Error>,
}

/// Synchronises once the snapshot holding the new links is loaded.
fn sync_after_reload(accounts: Vec<AccountId>, cx: &mut App) {
    let version = app_state::data(cx).version;
    let subscription = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = subscription.clone();
    let handle = cx.observe_global::<AppData>(move |cx| {
        let data = app_state::data(cx);
        if data.version != version && !data.loading {
            slot.borrow_mut().take();
            sync_accounts(accounts.clone(), cx);
        }
    });
    *subscription.borrow_mut() = Some(handle);
}

/// Reads balances and transactions of the accounts, plans them as an import, writes them in
/// one transaction (one import batch per account, undoable), logs each synchronisation.
pub fn sync_accounts(accounts: Vec<AccountId>, cx: &mut App) {
    if is_running(cx) || accounts.is_empty() {
        return;
    }
    let Some(credentials) = credentials() else {
        feedback::notify_error(cx, tr("bank_sync.not_configured"));
        return;
    };
    cx.set_global(SyncState { running: true });
    cx.refresh_windows();
    let snapshot = app_state::data(cx).snapshot.clone();
    let task = cx.background_executor().spawn(async move {
        let client = client(&credentials);
        accounts
            .into_iter()
            .map(|account_id| Outcome {
                account_id,
                bank_id: snapshot.account(account_id).and_then(|a| a.bank_id),
                result: client
                    .as_ref()
                    .map_err(|error| anyhow!("{error:#}"))
                    .and_then(|client| read_account(client, &snapshot, account_id)),
            })
            .collect::<Vec<Outcome>>()
    });
    cx.spawn(async move |cx| {
        let outcomes = task.await;
        cx.update(|cx| write_outcomes(outcomes, cx));
    })
    .detach();
}

fn read_account(client: &Client, s: &Snapshot, account_id: AccountId) -> anyhow::Result<Planned> {
    let link = s
        .eb_link(account_id)
        .ok_or_else(|| anyhow!("account not linked"))?;
    let uid = link
        .account_uid
        .as_deref()
        .ok_or_else(|| anyhow!("connect the bank again"))?;
    let from = sync_from(s, link);
    let balances = client.balances(uid)?;
    let transactions = client.transactions(uid, from)?;
    let statement = to_statement(
        &SessionAccount::default(),
        &transactions,
        &balances,
        link.trust_ids,
        dates::today(),
    );
    let plan = plan_bank_statement(s, account_id, &statement);
    let txs: Vec<NewTx> = plan
        .candidates
        .iter()
        .filter(|c| !c.duplicate && c.probable_duplicate_of.is_none())
        .map(|c| NewTx {
            account_id,
            booking_date: c.row.booking_date,
            value_date: c.row.value_date,
            amount: c.row.amount,
            currency: c.row.currency.clone(),
            category_id: c
                .proposal
                .as_ref()
                .filter(|p| p.sure)
                .map(|p| p.category_id),
            description: c.row.description.clone(),
            raw_description: None,
            external_id: c.row.external_id.clone(),
            fingerprint: c.fingerprint.clone(),
            import_batch_id: None,
        })
        .collect();
    let balance = plan.balance_points.first().copied();
    let new_rows = plan
        .candidates
        .iter()
        .filter(|c| !c.duplicate && c.probable_duplicate_of.is_none())
        .map(|c| &c.row);
    let gap = balance.and_then(|balance| balance_gap(s, account_id, balance, new_rows));
    Ok(Planned {
        txs,
        balance,
        gap,
        probable: plan.probable_duplicate_count(),
        rejected: statement.output.skipped.len(),
        synced_until: statement.output.rows.iter().map(|r| r.booking_date).max(),
    })
}

fn write_outcomes(outcomes: Vec<Outcome>, cx: &mut App) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let locale = app_state::settings(cx).locale;
    let labels: Vec<(AccountId, String)> = outcomes
        .iter()
        .map(|o| (o.account_id, snapshot.account_label(o.account_id)))
        .collect();
    // Messages built now (the errors are not Send).
    let mut messages: Vec<(bool, String)> = Vec::new();
    let mut records: Vec<SyncRecord> = Vec::new();
    let mut writes: Vec<Write> = Vec::new();
    let mut expired_banks: Vec<BankId> = Vec::new();
    for outcome in outcomes {
        let label = labels
            .iter()
            .find(|(id, _)| *id == outcome.account_id)
            .map(|(_, l)| l.clone())
            .unwrap_or_default();
        match outcome.result {
            Ok(planned) => {
                let mut message = rust_i18n::t!(
                    "bank_sync.synced",
                    account = label,
                    count = planned.txs.len()
                )
                .into_owned();
                if let (Some(gap), Some((_, amount))) = (planned.gap, planned.balance)
                    && !gap.gap.is_zero()
                {
                    let sign = if gap.gap.is_negative() { "" } else { "+" };
                    message.push_str(&rust_i18n::t!(
                        "bank_sync.balance_gap",
                        balance = format::money(amount, locale),
                        gap = format!("{sign}{}", format::money(gap.gap, locale)),
                        since = format::date(gap.since, locale)
                    ));
                }
                if planned.probable > 0 {
                    message.push_str(&rust_i18n::t!(
                        "bank_sync.probable_left",
                        count = planned.probable
                    ));
                }
                messages.push((true, message));
                records.push(SyncRecord {
                    account_id: outcome.account_id,
                    success: true,
                    tx_count: planned.txs.len(),
                    probable_count: planned.probable,
                    rejected_count: planned.rejected,
                    synced_until: planned.synced_until,
                    balance_gap_cents: planned.gap.map(|gap| gap.gap.cents()),
                    ..SyncRecord::default()
                });
                writes.push((outcome.account_id, planned.txs, planned.balance));
            }
            Err(error) => {
                let api = error.downcast_ref::<ApiError>();
                let expired = api.is_some_and(ApiError::is_expired_session);
                if expired && let Some(bank) = outcome.bank_id {
                    expired_banks.push(bank);
                }
                let reason = if expired {
                    tr("bank_sync.expired").to_string()
                } else {
                    format!("{error:#}")
                };
                messages.push((
                    false,
                    rust_i18n::t!("bank_sync.failed", account = label, reason = reason)
                        .into_owned(),
                ));
                records.push(SyncRecord {
                    account_id: outcome.account_id,
                    success: false,
                    error_code: Some(
                        api.map(|e| e.code.clone())
                            .unwrap_or_else(|| format!("{error:#}").chars().take(120).collect()),
                    ),
                    ..SyncRecord::default()
                });
            }
        }
    }
    let expired: Vec<EbBank> = expired_banks
        .iter()
        .filter_map(|id| snapshot.eb_bank(*id).cloned())
        .map(|bank| EbBank {
            valid_until: Some(Timestamp::now()),
            ..bank
        })
        .collect();
    app_state::run_write_then(
        cx,
        tr("import.failed"),
        move |db| {
            db.write(|conn| {
                for (account_id, txs, balance) in &writes {
                    let record = records
                        .iter_mut()
                        .find(|r| r.account_id == *account_id && r.success);
                    if !txs.is_empty() {
                        let batch = NewImportBatch {
                            source: "enablebanking".to_string(),
                            format_id: Some("Enable Banking".to_string()),
                            file_name: None,
                            file_sha1: None,
                            account_id: Some(*account_id),
                            tx_count: 0,
                        };
                        let balances: Vec<(Date, Money)> = balance.iter().copied().collect();
                        let (batch_id, _) =
                            paraige_store::imports::commit_import(conn, &batch, txs, &balances)?;
                        if let Some(record) = record {
                            record.import_batch_id = Some(batch_id);
                        }
                    } else if let Some((date, amount)) = balance {
                        paraige_store::balances::upsert(
                            conn,
                            &BalancePoint {
                                account_id: *account_id,
                                date: *date,
                                amount: *amount,
                                source: BalanceSource::EnableBanking,
                                import_batch_id: None,
                            },
                        )?;
                    }
                }
                for record in &records {
                    paraige_store::enable_banking::record_sync(conn, record)?;
                }
                for bank in &expired {
                    paraige_store::enable_banking::save_bank(conn, bank)?;
                }
                Ok(())
            })
        },
        move |_, cx| {
            cx.set_global(SyncState { running: false });
            for (ok, message) in messages {
                if ok {
                    feedback::notify_success(cx, message);
                } else {
                    feedback::notify_error(cx, message);
                }
            }
        },
    );
    // A failed write leaves the flag set otherwise: cleared again after a moment.
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_secs(30))
            .await;
        cx.update(|cx| cx.set_global(SyncState { running: false }));
    })
    .detach();
}

// --- Pages ------------------------------------------------------------------------------------

/// Block of the account's page: "Relier à Enable Banking", or the link (bank, authorisation,
/// last synchronisation) with "Synchroniser" and "Délier". None when the feature is off.
pub fn account_block(account_id: AccountId, cx: &App) -> Option<gpui_kit::Div> {
    let settings = app_state::settings(cx);
    let snapshot = app_state::data(cx).snapshot.clone();
    let link = snapshot.eb_link(account_id);
    if !settings.eb_enabled && link.is_none() {
        return None;
    }
    let locale = settings.locale;
    let muted = cx.theme().muted_foreground;
    let running = is_running(cx);
    let bank = snapshot
        .account(account_id)
        .and_then(|a| a.bank_id)
        .and_then(|bank| snapshot.eb_bank(bank))
        .cloned();
    let now = Timestamp::now();
    let body = match link {
        None => v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("bank_sync.not_linked")),
            )
            .child(
                h_flex().child(
                    Button::new("eb-link")
                        .label(tr("bank_sync.link"))
                        .icon(IconName::Landmark)
                        .small()
                        .on_click(move |_, window, cx| {
                            open_link_sheet(account_id, false, window, cx)
                        }),
                ),
            ),
        Some(link) => {
            let authorised = bank.as_ref().is_some_and(|b| b.is_authorised(now));
            // Within the alert's threshold: renewing is offered.
            let threshold =
                jiff::SignedDuration::from_hours(24 * i64::from(settings.alerts_eb_expiry_days));
            let ends_soon = bank
                .as_ref()
                .and_then(|b| b.valid_until)
                .is_some_and(|until| until.duration_since(now) <= threshold);
            let bank_line = bank.as_ref().map_or_else(String::new, |b| {
                let until = b
                    .valid_until
                    .map(|t| crate::price_fetcher::local_time(t, locale))
                    .unwrap_or_default();
                if authorised {
                    rust_i18n::t!("bank_sync.linked_to", bank = b.aspsp_name, until = until)
                        .into_owned()
                } else {
                    rust_i18n::t!("bank_sync.linked_expired", bank = b.aspsp_name).into_owned()
                }
            });
            let last = link.last_sync.map_or_else(
                || tr("bank_sync.never_synced").to_string(),
                |t| {
                    rust_i18n::t!(
                        "bank_sync.last_sync",
                        when = crate::price_fetcher::local_time(t, locale)
                    )
                    .into_owned()
                },
            );
            let mut buttons = h_flex().gap_2();
            buttons = if authorised {
                buttons
                    .child(
                        Button::new("eb-sync")
                            .label(tr("bank_sync.sync"))
                            .icon(IconName::RefreshCw)
                            .primary()
                            .small()
                            .loading(running)
                            .disabled(running)
                            .on_click(move |_, _, cx| sync_accounts(vec![account_id], cx)),
                    )
                    .children(ends_soon.then(|| {
                        Button::new("eb-renew")
                            .label(tr("bank_sync.renew"))
                            .icon(IconName::ExternalLink)
                            .small()
                            .on_click(move |_, window, cx| {
                                open_link_sheet(account_id, true, window, cx)
                            })
                    }))
            } else {
                buttons.child(
                    Button::new("eb-reconnect")
                        .label(tr("bank_sync.reconnect"))
                        .icon(IconName::ExternalLink)
                        .primary()
                        .small()
                        .on_click(move |_, window, cx| {
                            open_link_sheet(account_id, false, window, cx)
                        }),
                )
            };
            buttons = buttons.child(
                Button::new("eb-unlink")
                    .label(tr("bank_sync.unlink"))
                    .small()
                    .on_click(move |_, window, cx| {
                        feedback::confirm_dialog(
                            window,
                            cx,
                            tr("bank_sync.unlink_confirm_title"),
                            tr("bank_sync.unlink_confirm"),
                            tr("bank_sync.unlink"),
                            true,
                            move |_, cx| unlink_account(account_id, cx),
                        );
                    }),
            );
            v_flex()
                .gap_2()
                .child(div().text_sm().child(bank_line))
                .child(div().text_sm().text_color(muted).child(last))
                .child(buttons)
        }
    };
    Some(crate::ui::layout::card(
        cx,
        Some(tr("bank_sync.title")),
        body,
    ))
}

/// "Synchroniser tout" of the Import page: None when nothing can be synchronised.
pub fn sync_all_button(cx: &App) -> Option<Button> {
    if !app_state::settings(cx).eb_enabled {
        return None;
    }
    let accounts = syncable_accounts(&app_state::data(cx).snapshot);
    if accounts.is_empty() {
        return None;
    }
    let running = is_running(cx);
    Some(
        Button::new("eb-sync-all")
            .label(tr("bank_sync.sync_all"))
            .icon(IconName::Landmark)
            .small()
            .loading(running)
            .disabled(running)
            .on_click(move |_, _, cx| sync_accounts(accounts.clone(), cx)),
    )
}

/// Unlinks one account (its transactions stay). The last account of a bank unlinks the bank:
/// its authorisation is closed at Enable Banking.
pub fn unlink_account(account_id: AccountId, cx: &mut App) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let bank_id = snapshot.account(account_id).and_then(|a| a.bank_id);
    let others = snapshot.eb_links.iter().any(|link| {
        link.account_id != account_id
            && snapshot.account(link.account_id).and_then(|a| a.bank_id) == bank_id
    });
    if let (Some(bank_id), false) = (bank_id, others) {
        unlink_bank(bank_id, cx);
        return;
    }
    app_state::run_write(cx, tr("admin.save_failed"), move |db| {
        db.write(|conn| paraige_store::enable_banking::unlink_account(conn, account_id))
    });
}

/// Unlinks a bank: closes its authorisation at Enable Banking, removes its links.
pub fn unlink_bank(bank_id: BankId, cx: &mut App) {
    let session = app_state::data(cx)
        .snapshot
        .eb_bank(bank_id)
        .and_then(|bank| bank.session_id.clone());
    if let Some(session) = session {
        close_session(session, cx);
    }
    app_state::run_write(cx, tr("admin.save_failed"), move |db| {
        db.write(|conn| paraige_store::enable_banking::unlink_bank(conn, bank_id))
    });
}

/// Closes an authorisation at Enable Banking, in the background (a failure is only logged:
/// it ends by itself at its date).
fn close_session(session: String, cx: &mut App) {
    let Some(credentials) = credentials() else {
        return;
    };
    cx.background_executor()
        .spawn(async move {
            if let Err(error) = client(&credentials).and_then(|c| c.delete_session(&session)) {
                log::warn!("cannot close the Enable Banking session: {error:#}");
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses() {
        assert_eq!(
            local_address("http://localhost:9999/api/enablebanking/callback").unwrap(),
            ("127.0.0.1".to_string(), 9999)
        );
        assert_eq!(
            local_address("http://127.0.0.1/cb").unwrap(),
            ("127.0.0.1".to_string(), 80)
        );
        assert!(local_address("https://localhost:9999/cb").is_err());
        assert!(local_address("http://example.com:9999/cb").is_err());
    }

    #[test]
    fn usable_return_addresses() {
        assert!(usable_redirect("https://localhost:9999/callback"));
        assert!(usable_redirect("https://localhost:9999"));
        assert!(usable_redirect("https://127.0.0.1/cb?x=1"));
        assert!(usable_redirect(
            "http://localhost:9999/api/enablebanking/callback"
        ));
        assert!(!usable_redirect("https://example.com/callback"));
        assert!(!usable_redirect("https://localhost.example.com/callback"));
        assert!(!usable_redirect("http://example.com:9999/cb"));
        assert!(!usable_redirect("localhost:9999"));
    }

    #[test]
    fn callback_parameters() {
        let params = query_params("GET /cb?code=ab%2Fc+d&state=xyz HTTP/1.1\r\nHost: x\r\n\r\n");
        assert_eq!(
            params,
            [
                ("code".to_string(), "ab/c d".to_string()),
                ("state".to_string(), "xyz".to_string())
            ]
        );
        assert!(query_params("GET /favicon.ico HTTP/1.1").is_empty());
    }

    #[test]
    fn pasted_addresses() {
        let state = "abc";
        let url = format!("{PRODUCTION_REDIRECT_URL}?state=abc&code=C%2F1#x");
        assert_eq!(pasted_code(&url, state), Ok("C/1".to_string()));
        assert_eq!(pasted_code("  C1  ", state), Ok("C1".to_string()));
        assert_eq!(
            pasted_code("https://x/?code=C1&state=other", state),
            Err("bank_sync.paste_other_state")
        );
        assert_eq!(
            pasted_code("https://x/?error=access_denied&state=abc", state),
            Err("bank_sync.paste_refused")
        );
        assert_eq!(
            pasted_code("https://x/?state=abc", state),
            Err("bank_sync.paste_no_code")
        );
        assert_eq!(pasted_code(" ", state), Err("bank_sync.paste_empty"));
    }

    #[test]
    fn production_returns_by_pasting() {
        assert!(listen(PRODUCTION_REDIRECT_URL).unwrap().is_none());
        assert!(listen("http://127.0.0.1:0/cb").unwrap().is_some());
    }

    #[test]
    fn a_pasted_code_ends_the_wait() {
        let pasted = Mutex::new(Some("C2".to_string()));
        let cancel = AtomicBool::new(false);
        assert_eq!(wait_for_code(None, "S", &cancel, &pasted).unwrap(), "C2");
    }

    #[test]
    fn waits_for_the_code() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = AtomicBool::new(false);
        let client = std::thread::spawn(move || {
            let send = |path: &str| {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(stream, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
                let mut answer = String::new();
                let _ = stream.read_to_string(&mut answer);
                answer
            };
            assert!(send("/favicon.ico").starts_with("HTTP/1.1 404"));
            assert!(send("/cb?code=C1&state=S").starts_with("HTTP/1.1 200"));
        });
        let pasted = Mutex::new(None);
        assert_eq!(
            wait_for_code(Some(listener), "S", &cancel, &pasted).unwrap(),
            "C1"
        );
        client.join().unwrap();
    }
}
