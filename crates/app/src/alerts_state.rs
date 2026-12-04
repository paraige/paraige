//! Alerts of the app (RUST/24-alertes.md), kept in a global: computed again when the data or
//! the settings change, and every hour (alerts depend on the date; the import folder is
//! scanned again).

use std::path::Path;
use std::time::Duration;

use gpui_kit::{App, Global};
use paraige_core::alerts::{Alert, AlertContext, Severity, dismissed, evaluate};
use paraige_core::import::{already_imported, file_sha1};
use paraige_core::settings::Settings;
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, dates};

use crate::app_state::{self, AppData};

#[derive(Default)]
pub struct AlertsState {
    pub alerts: Vec<Alert>,
    pub dismissed: Vec<Alert>,
    /// CSV files of the import folder not imported yet (last scan).
    pub files_to_import: usize,
    /// What the alerts were computed from: (snapshot version, settings, files, day, latest
    /// published version).
    computed_for: Option<(u64, Settings, usize, Date, Option<String>)>,
}

impl Global for AlertsState {}

impl AlertsState {
    /// Warnings and errors: the sidebar badge and the Home banner.
    pub fn attention_count(&self) -> usize {
        self.alerts
            .iter()
            .filter(|alert| alert.severity != Severity::Info)
            .count()
    }
}

pub fn state(cx: &App) -> &AlertsState {
    cx.global::<AlertsState>()
}

/// Computes the alerts again if the data, the settings, the files, the day or the latest
/// published version changed (well under a millisecond).
pub fn refresh(cx: &mut App) {
    let data = app_state::data(cx);
    let key = (
        data.version,
        data.settings.clone(),
        state(cx).files_to_import,
        dates::today(),
        crate::update_check::latest_version(cx),
    );
    if state(cx).computed_for.as_ref() == Some(&key) {
        return;
    }
    let snapshot = data.snapshot.clone();
    let ctx = AlertContext {
        today: key.3,
        settings: &key.1,
        files_to_import: key.2,
        latest_version: key.4.as_deref(),
    };
    let alerts = evaluate(&snapshot, &ctx);
    let ignored = dismissed(&snapshot, &ctx);
    let state = cx.global_mut::<AlertsState>();
    state.alerts = alerts;
    state.dismissed = ignored;
    state.computed_for = Some(key);
}

/// Statement files under `dir` that no import brought yet (same content or legacy same name).
fn count_new_files(dir: &Path, s: &Snapshot) -> usize {
    crate::pages::import_files(dir)
        .into_iter()
        .filter(|path| {
            let Ok(bytes) = std::fs::read(path) else {
                return false;
            };
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            already_imported(s, &file_sha1(&bytes), &name).is_none()
        })
        .count()
}

/// Scans the import folder in the background, then computes the alerts again.
pub fn scan_import_folder(cx: &mut App) {
    let Some(dir) = app_state::settings(cx).import_dir.clone() else {
        cx.global_mut::<AlertsState>().files_to_import = 0;
        refresh(cx);
        return;
    };
    let snapshot = app_state::data(cx).snapshot.clone();
    let task = cx
        .background_executor()
        .spawn(async move { count_new_files(Path::new(&dir), &snapshot) });
    cx.spawn(async move |cx| {
        let count = task.await;
        cx.update(|cx| {
            cx.global_mut::<AlertsState>().files_to_import = count;
            refresh(cx);
        });
    })
    .detach();
}

/// Call once at start: the global, its updates on new data, the hourly scan.
pub fn start(cx: &mut App) {
    cx.set_global(AlertsState::default());
    cx.observe_global::<AppData>(refresh).detach();
    cx.spawn(async move |cx| {
        // Let the first snapshot load.
        cx.background_executor().timer(Duration::from_secs(3)).await;
        loop {
            cx.update(scan_import_folder);
            cx.background_executor()
                .timer(Duration::from_secs(3600))
                .await;
        }
    })
    .detach();
}

/// Adds the alert to the dismissed ones (saved in the settings).
pub fn dismiss(key: &str, cx: &mut App) {
    let mut settings = app_state::settings(cx).clone();
    if !settings.alerts_dismissed.iter().any(|k| k == key) {
        settings.alerts_dismissed.push(key.to_string());
    }
    app_state::save_settings(settings, cx);
}

/// Shows a dismissed alert again.
pub fn restore(key: &str, cx: &mut App) {
    let mut settings = app_state::settings(cx).clone();
    settings.alerts_dismissed.retain(|k| k != key);
    app_state::save_settings(settings, cx);
}
