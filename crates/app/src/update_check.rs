//! Newer version of Paraige: asks GitHub for the latest release at start, then once a day
//! while the app runs (setting `update_check`, on by default). Only the version number is
//! requested; nothing about the user is sent (generic User-Agent, see `paraige_fetch::agent`).
//!
//! The result feeds the alert "update_available" (`alerts_state`), the Home banner and
//! Settings › About. `PARAIGE_NO_FETCH=1` disables it, like the price updates.

use std::time::Duration;

use gpui_kit::{App, Global};
use paraige_core::Timestamp;
use paraige_fetch::release::{self, Release};

use crate::{alerts_state, app_state};

/// Time between two automatic checks.
const EVERY: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Default, PartialEq)]
pub enum UpdateStatus {
    /// Not checked since the app started (check off, or not yet).
    #[default]
    NotChecked,
    Checking,
    /// The latest release, which may be this version or an older one (a newer one is
    /// `Available`).
    UpToDate(Release),
    Available(Release),
    Failed(String),
}

#[derive(Default)]
pub struct UpdateState {
    pub status: UpdateStatus,
    /// End of the last check, successful or not.
    pub checked_at: Option<Timestamp>,
}

impl Global for UpdateState {}

pub fn state(cx: &App) -> &UpdateState {
    cx.global::<UpdateState>()
}

/// Latest published version, for the alerts: None when unknown or when the check is off.
pub fn latest_version(cx: &App) -> Option<String> {
    if !app_state::settings(cx).update_check {
        return None;
    }
    match &state(cx).status {
        UpdateStatus::UpToDate(release) | UpdateStatus::Available(release) => {
            Some(release.version.clone())
        }
        _ => None,
    }
}

/// Page of the new release (or of every release when none was found).
pub fn release_url(cx: &App) -> String {
    match &state(cx).status {
        UpdateStatus::Available(release) => release.url.clone(),
        _ => release::RELEASES_PAGE.to_string(),
    }
}

/// Call once at start: the global, then a check a few seconds after start and every day.
pub fn start(cx: &mut App) {
    cx.set_global(UpdateState::default());
    if std::env::var_os("PARAIGE_NO_FETCH").is_some() {
        log::info!("update check disabled (PARAIGE_NO_FETCH)");
        return;
    }
    cx.spawn(async move |cx| {
        // After the first snapshot and the first price update have started.
        cx.background_executor().timer(Duration::from_secs(8)).await;
        loop {
            cx.update(|cx| {
                let due = state(cx)
                    .checked_at
                    .is_none_or(|at| Timestamp::now().duration_since(at).unsigned_abs() >= EVERY);
                if app_state::settings(cx).update_check && due {
                    check_now(cx);
                }
            });
            // Hourly wake-ups: a computer that slept still checks once a day.
            cx.background_executor()
                .timer(Duration::from_secs(3600))
                .await;
        }
    })
    .detach();
}

/// Asks GitHub now (button "Vérifier maintenant", or the setting just turned on).
pub fn check_now(cx: &mut App) {
    if state(cx).status == UpdateStatus::Checking {
        return;
    }
    cx.global_mut::<UpdateState>().status = UpdateStatus::Checking;
    let task = cx
        .background_executor()
        .spawn(async move { release::latest_release(&paraige_fetch::agent()) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let status = match result {
                Ok(release)
                    if paraige_core::version::is_newer(
                        &release.version,
                        paraige_core::version::CURRENT,
                    ) =>
                {
                    log::info!("Paraige {} is available", release.version);
                    UpdateStatus::Available(release)
                }
                Ok(release) => UpdateStatus::UpToDate(release),
                Err(error) => {
                    log::warn!("update check failed: {error:#}");
                    UpdateStatus::Failed(format!("{error:#}"))
                }
            };
            let state = cx.global_mut::<UpdateState>();
            state.status = status;
            state.checked_at = Some(Timestamp::now());
            alerts_state::refresh(cx);
        });
    })
    .detach();
}
