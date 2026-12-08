//! Application-wide state (`AppData`, a GPUI global) and the only ways to touch the database:
//! `reload_snapshot`, `run_write` and `save_settings`. Pages read `AppData.snapshot` and never
//! call the database themselves. See RUST/04-snapshot.md.

use std::sync::Arc;

use gpui_kit::{App, Global, SharedString};
use paraige_core::settings::{Locale, Settings, ThemePreference};
use paraige_core::snapshot::Snapshot;
use paraige_store::Db;

use crate::nav::Route;

/// Everything the UI shows, plus the database handle.
pub struct AppData {
    pub db: Arc<Db>,
    /// Data currently shown. Replaced (never modified) after each reload.
    pub snapshot: Arc<Snapshot>,
    /// UI preferences, applied immediately when changed.
    pub settings: Settings,
    /// +1 each time a new snapshot replaces the previous one.
    pub version: u64,
    /// A reload is running.
    pub loading: bool,
    /// Duration of the last successful load, for the sidebar footer.
    pub last_load_ms: Option<u128>,
    /// A price update is running (RUST/17-prix-automatiques.md).
    pub fetch_running: bool,
    /// Messages to show; the shell displays then empties this list.
    pub notices: Vec<Notice>,
    /// Number of reloads requested so far: only the result of the latest one is kept.
    reload_requests: u64,
    /// Page a page asked to open (row click…); the shell opens it and clears this.
    navigation_request: Option<Route>,
}

impl Global for AppData {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Success,
    Error,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub kind: NoticeKind,
    pub message: SharedString,
}

impl Notice {
    pub fn success(message: impl Into<SharedString>) -> Notice {
        Notice {
            kind: NoticeKind::Success,
            message: message.into(),
        }
    }

    pub fn error(message: impl Into<SharedString>) -> Notice {
        Notice {
            kind: NoticeKind::Error,
            message: message.into(),
        }
    }
}

/// Registers `AppData` with an empty snapshot and applies the stored preferences. Call once,
/// after `gpui_kit::init` and **before** opening the window (no flash of the wrong theme).
pub fn init(db: Db, settings: Settings, cx: &mut App) {
    apply_theme(settings.theme, cx);
    apply_locale(settings.locale);
    paraige_core::format::set_reference_currency(&settings.reference_currency);
    cx.set_global(AppData {
        db: Arc::new(db),
        snapshot: Arc::new(Snapshot::empty()),
        settings,
        version: 0,
        loading: false,
        last_load_ms: None,
        fetch_running: false,
        notices: Vec::new(),
        reload_requests: 0,
        navigation_request: None,
    });
}

/// What a page's cached content depends on: the data **and** the language (translated column
/// titles, labels…). A page keeps the key it was built with and rebuilds when it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewKey {
    version: u64,
    locale: Locale,
}

pub fn view_key(cx: &App) -> ViewKey {
    let data = cx.global::<AppData>();
    ViewKey {
        version: data.version,
        locale: data.settings.locale,
    }
}

pub fn data(cx: &App) -> &AppData {
    cx.global::<AppData>()
}

pub fn settings(cx: &App) -> &Settings {
    &cx.global::<AppData>().settings
}

/// Reloads the whole snapshot in the background. The current one stays visible meanwhile.
pub fn reload_snapshot(cx: &mut App) {
    let data = cx.global_mut::<AppData>();
    data.loading = true;
    data.reload_requests += 1;
    let request = data.reload_requests;
    let db = data.db.clone();

    let task = cx.background_executor().spawn(async move {
        let started = std::time::Instant::now();
        paraige_store::snapshot::load(&db).map(|snapshot| (snapshot, started.elapsed().as_millis()))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let data = cx.global_mut::<AppData>();
            if request != data.reload_requests {
                return; // a newer reload is running: its result wins
            }
            data.loading = false;
            match result {
                Ok((snapshot, millis)) => {
                    data.snapshot = Arc::new(snapshot);
                    data.version += 1;
                    data.last_load_ms = Some(millis);
                }
                Err(error) => {
                    log::error!("snapshot reload failed: {error:#}");
                    // Keep the previous snapshot.
                    data.notices.push(Notice::error(format!("{error:#}")));
                }
            }
        });
    })
    .detach();
}

/// Runs a database write in the background, then reloads the snapshot.
/// On error, shows an error notice starting with `label` (what was being done).
///
/// ```ignore
/// run_write(cx, tr("tx.set_category"), move |db| {
///     db.write(|conn| paraige_store::txs::set_category(conn, &ids, Some(category_id)).map(|_| ()))
/// });
/// ```
pub fn run_write(
    cx: &mut App,
    label: impl Into<SharedString>,
    job: impl FnOnce(&Db) -> anyhow::Result<()> + Send + 'static,
) {
    run_write_then(cx, label, job, |(), _| {});
}

/// Like `run_write`, then calls `on_success` with the job's result (e.g. the id of a created
/// account, to open its page).
pub fn run_write_then<T: Send + 'static>(
    cx: &mut App,
    label: impl Into<SharedString>,
    job: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static,
    on_success: impl FnOnce(T, &mut App) + 'static,
) {
    spawn_write(cx, label.into(), job, move |value, cx| {
        reload_snapshot(cx);
        on_success(value, cx);
    });
}

/// Changes the preferences: applied immediately, then saved in the background. No reload,
/// except for the reference currency (every value of the snapshot is converted to it).
pub fn save_settings(new_settings: Settings, cx: &mut App) {
    let previous = std::mem::replace(
        &mut cx.global_mut::<AppData>().settings,
        new_settings.clone(),
    );
    if previous.theme != new_settings.theme {
        apply_theme(new_settings.theme, cx);
    }
    if previous.locale != new_settings.locale {
        apply_locale(new_settings.locale);
        crate::set_app_menus(cx);
        cx.refresh_windows();
    }
    let currency_changed = previous.reference_currency != new_settings.reference_currency;
    if currency_changed {
        paraige_core::format::set_reference_currency(&new_settings.reference_currency);
    }
    let label = crate::i18n::tr("settings.save_failed");
    spawn_write(
        cx,
        label,
        move |db| db.write(|conn| paraige_store::settings::save(conn, &new_settings)),
        move |(), cx| {
            if currency_changed {
                reload_snapshot(cx);
            }
        },
    );
}

pub fn set_theme(theme: ThemePreference, cx: &mut App) {
    let mut new_settings = settings(cx).clone();
    new_settings.theme = theme;
    save_settings(new_settings, cx);
}

/// Shows or hides a page in the sidebar (Settings page, saved).
/// Counts a type of the financial wealth as available quickly, or not (Home).
pub fn set_available(code: &str, available: bool, cx: &mut App) {
    let mut new_settings = settings(cx).clone();
    new_settings.set_available(code, available);
    save_settings(new_settings, cx);
}

pub fn set_sidebar_visible(page_code: &str, visible: bool, cx: &mut App) {
    let mut new_settings = settings(cx).clone();
    new_settings.set_hidden_in_sidebar(page_code, !visible);
    save_settings(new_settings, cx);
}

/// Whether the collapsible sections of the pages start open (pages opened afterwards).
pub fn set_sections_open_by_default(open: bool, cx: &mut App) {
    let mut new_settings = settings(cx).clone();
    new_settings.sections_collapsed = !open;
    save_settings(new_settings, cx);
}

pub fn set_locale(locale: Locale, cx: &mut App) {
    let mut new_settings = settings(cx).clone();
    new_settings.locale = locale;
    save_settings(new_settings, cx);
}

/// Applies a theme preference (see `themes`). Repaints every window.
pub fn apply_theme(theme: ThemePreference, cx: &mut App) {
    crate::themes::apply(theme, cx);
}

/// Asks the shell to open `route` (from a page: row click, link…).
pub fn navigate_to(route: Route, cx: &mut App) {
    cx.global_mut::<AppData>().navigation_request = Some(route);
}

/// Takes the pending navigation request, if any.
pub fn take_navigation_request(cx: &mut App) -> Option<Route> {
    // Nothing pending: do not touch the global, its observers would be notified again.
    cx.global::<AppData>().navigation_request.as_ref()?;
    cx.global_mut::<AppData>().navigation_request.take()
}

/// Queues a message for the shell to show.
pub fn push_notice(notice: Notice, cx: &mut App) {
    cx.global_mut::<AppData>().notices.push(notice);
}

/// Takes the pending messages (the list becomes empty).
pub fn take_notices(cx: &mut App) -> Vec<Notice> {
    if cx.global::<AppData>().notices.is_empty() {
        return Vec::new(); // do not touch the global: observers would be notified again
    }
    std::mem::take(&mut cx.global_mut::<AppData>().notices)
}

/// Runs `job` on a background thread, then `on_success` on the UI thread, or shows an error.
fn spawn_write<T: Send + 'static>(
    cx: &mut App,
    label: SharedString,
    job: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static,
    on_success: impl FnOnce(T, &mut App) + 'static,
) {
    let db = cx.global::<AppData>().db.clone();
    let task = cx.background_executor().spawn(async move { job(&db) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(value) => on_success(value, cx),
            Err(error) => {
                log::error!("{label}: {error:#}");
                push_notice(Notice::error(format!("{label} : {error:#}")), cx);
            }
        });
    })
    .detach();
}

/// Sets the language of Paraige's texts and of gpui-component's built-in texts.
fn apply_locale(locale: Locale) {
    rust_i18n::set_locale(locale.code());
    gpui_kit::component::set_locale(locale.code());
}
