//! Automatic price updates (RUST/17-prix-automatiques.md): at start-up, then every
//! `fetch.interval_hours`, and from the buttons. The exchange rates of the currencies in use
//! (`paraige_core::fx`) are brought up to date at the same time; none is asked for when only
//! euros are used. The network calls run on a background thread;
//! one update at a time (`AppData::fetch_running`).
//!
//! `PARAIGE_NO_FETCH=1` disables the automatic updates (screenshots, tests on a synthetic base).

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::App;
use paraige_core::dates;
use paraige_core::fx::{self, FxJob};
use paraige_core::ids::AssetId;
use paraige_core::model::{FetchStatus, FxRate, PricePoint, PriceSource};
use paraige_core::price_fetch::{self, ApiKeys, FetchJob};
use paraige_core::{Date, Decimal, Timestamp};
use paraige_fetch::Extensions;
use paraige_store::Db;
use paraige_store::local_config::{self, LocalConfig};

use crate::app_state::{self, AppData, Notice};
use crate::i18n::tr;

/// Name of a price source, e.g. "JustETF", "Script goldfr", "Programme argus".
pub fn source_label(source: &PriceSource) -> String {
    match source {
        PriceSource::Script(name) | PriceSource::Command(name) => {
            format!("{} {name}", tr(source.i18n_key()))
        }
        _ => tr(source.i18n_key()).to_string(),
    }
}

/// "02/12/2026 08:12", in the local time zone.
pub fn local_time(timestamp: Timestamp, locale: paraige_core::settings::Locale) -> String {
    let zoned = timestamp.to_zoned_datetime(jiff::tz::TimeZone::system());
    format!(
        "{} {}",
        paraige_core::format::date(zoned.date(), locale),
        zoned.strftime("%H:%M")
    )
}

/// What one update did.
struct Outcome {
    ok: usize,
    errors: usize,
}

/// Starts the periodic updates. Call once, after the first snapshot load was requested.
pub fn start_scheduler(cx: &mut App) {
    if std::env::var_os("PARAIGE_NO_FETCH").is_some() {
        log::info!("automatic price updates disabled (PARAIGE_NO_FETCH)");
        return;
    }
    watch_currencies(cx);
    cx.spawn(async move |cx| {
        // Let the first snapshot load.
        cx.background_executor().timer(Duration::from_secs(5)).await;
        loop {
            let hours = cx.update(|cx| {
                let settings = app_state::settings(cx);
                if settings.fetch_enabled && app_state::data(cx).version > 0 {
                    run(cx, None, false);
                }
                app_state::settings(cx).fetch_interval_hours
            });
            cx.background_executor()
                .timer(Duration::from_secs(u64::from(hours) * 3600))
                .await;
        }
    })
    .detach();
}

/// A currency appears (new account in dollars, another reference currency…): its rates are
/// fetched at once, not at the next scheduled update. Checked once per data version; the
/// first load is left to the scheduler.
fn watch_currencies(cx: &mut App) {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::rc::Rc;

    let seen: Rc<RefCell<(u64, Option<BTreeSet<String>>)>> = Rc::default();
    cx.observe_global::<AppData>(move |cx| {
        let data = app_state::data(cx);
        let mut seen = seen.borrow_mut();
        if data.version == 0 || data.version == seen.0 {
            return;
        }
        seen.0 = data.version;
        let today = dates::today();
        let currencies: BTreeSet<String> = fx::currencies_needed(&data.snapshot, today)
            .into_keys()
            .collect();
        let previous = seen.1.replace(currencies.clone());
        let new = previous.is_some_and(|previous| !currencies.is_subset(&previous));
        if new && data.settings.fetch_enabled && !data.fetch_running {
            log::info!("new currency to convert: fetching its exchange rates");
            drop(seen);
            run(cx, None, false);
        }
    })
    .detach();
}

/// Updates now: every asset not yet up to date today (`only` = None), or one asset, even if
/// already up to date.
pub fn run_now(cx: &mut App, only: Option<AssetId>) {
    run(cx, only, true);
}

/// Reads `local.json` (API keys, programs). An unreadable file counts as empty, with a notice.
pub fn load_local(cx: &mut App) -> LocalConfig {
    let loaded = local_config::default_path().and_then(|path| local_config::load(&path));
    match loaded {
        Ok(config) => config,
        Err(error) => {
            log::error!("cannot read the local configuration: {error:#}");
            app_state::push_notice(Notice::error(format!("{error:#}")), cx);
            LocalConfig::default()
        }
    }
}

/// Folder of the user's Lua scripts (next to `local.json`).
pub fn scripts_dir() -> Option<PathBuf> {
    local_config::default_path()
        .ok()
        .map(|path| local_config::scripts_dir(&path))
}

/// Scripts and programs of `config`, for `paraige_fetch::fetch`.
pub fn extensions(config: &LocalConfig) -> Extensions {
    Extensions {
        scripts_dir: scripts_dir(),
        commands: config.command_specs(),
    }
}

/// Fetches the prices of `job` without saving anything (button "Tester" of the asset form).
/// `on_done` gets the last price found, or the error.
pub fn test_source(
    cx: &mut App,
    job: FetchJob,
    on_done: impl FnOnce(Result<(Date, Decimal), String>, &mut App) + 'static,
) {
    let config = load_local(cx);
    let (keys, extensions) = (config.api_keys(), extensions(&config));
    let task = cx.background_executor().spawn(async move {
        paraige_fetch::fetch(&paraige_fetch::agent(), &job, &keys, &extensions)
            .map_err(|error| format!("{error:#}"))
            .and_then(|fetched| {
                fetched
                    .quotes
                    .last()
                    .copied()
                    .ok_or_else(|| "no price".to_string())
            })
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| on_done(result, cx));
    })
    .detach();
}

fn run(cx: &mut App, only: Option<AssetId>, manual: bool) {
    if app_state::data(cx).fetch_running {
        if manual {
            app_state::push_notice(Notice::error(tr("fetch.already_running")), cx);
        }
        return;
    }
    let snapshot = app_state::data(cx).snapshot.clone();
    let today = dates::today();
    let jobs = price_fetch::fetch_jobs(&snapshot, today, only);
    // Rates with a full update only (not with the "update" button of one asset).
    let fx_jobs = if only.is_none() {
        fx::fx_jobs(&snapshot, today)
    } else {
        Vec::new()
    };
    if jobs.is_empty() && fx_jobs.is_empty() {
        if manual {
            app_state::push_notice(Notice::success(tr("fetch.nothing_to_do")), cx);
        }
        return;
    }
    let config = load_local(cx);
    let (keys, extensions) = (config.api_keys(), extensions(&config));
    let db = app_state::data(cx).db.clone();
    cx.global_mut::<AppData>().fetch_running = true;
    log::info!(
        "price update: {} asset(s), {} exchange rate range(s)",
        jobs.len(),
        fx_jobs.len()
    );

    let task = cx.background_executor().spawn(async move {
        let outcome = fetch_and_save(&db, &snapshot, &jobs, &fx_jobs, &keys, &extensions);
        // Statuses or prices could not be saved: shown as an error.
        outcome.map_err(|error| format!("{error:#}"))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            cx.global_mut::<AppData>().fetch_running = false;
            match result {
                Ok(outcome) => {
                    let message =
                        rust_i18n::t!("fetch.done", ok = outcome.ok, errors = outcome.errors)
                            .into_owned();
                    let notice = if outcome.errors == 0 {
                        Notice::success(message)
                    } else {
                        Notice::error(message)
                    };
                    app_state::push_notice(notice, cx);
                }
                Err(error) => {
                    log::error!("price update: {error}");
                    app_state::push_notice(
                        Notice::error(format!("{} : {error}", tr("fetch.failed"))),
                        cx,
                    );
                }
            }
            app_state::reload_snapshot(cx);
        });
    })
    .detach();
}

/// Blocking (background thread): fetches each asset in turn, pausing between requests, then
/// the exchange rates, then saves the prices, the statuses, the codes found and the rates, in
/// one write.
fn fetch_and_save(
    db: &Db,
    snapshot: &paraige_core::snapshot::Snapshot,
    jobs: &[FetchJob],
    fx_jobs: &[FxJob],
    keys: &ApiKeys,
    extensions: &Extensions,
) -> anyhow::Result<Outcome> {
    let agent = paraige_fetch::agent();
    let mut prices: Vec<PricePoint> = Vec::new();
    let mut statuses: Vec<FetchStatus> = Vec::new();
    let mut resolved: Vec<(AssetId, String)> = Vec::new();
    let mut outcome = Outcome { ok: 0, errors: 0 };

    for (index, job) in jobs.iter().enumerate() {
        if index > 0 {
            std::thread::sleep(paraige_fetch::pause_after(&jobs[index - 1].source, keys));
        }
        let now = Timestamp::now();
        match paraige_fetch::fetch(&agent, job, keys, extensions) {
            Ok(fetched) => {
                log::info!(
                    "price update: asset {} ({}): {} price(s)",
                    job.asset_id,
                    job.code,
                    fetched.quotes.len()
                );
                prices.extend(price_fetch::prices_to_save(
                    snapshot,
                    job.asset_id,
                    &job.source,
                    &fetched.quotes,
                ));
                if let Some(code) = fetched.resolved_code {
                    resolved.push((job.asset_id, code));
                }
                statuses.push(FetchStatus {
                    asset_id: job.asset_id,
                    last_attempt_at: now,
                    last_ok_at: Some(now),
                    last_error: None,
                });
                outcome.ok += 1;
            }
            Err(error) => {
                let message = format!("{error:#}");
                log::warn!(
                    "price update: asset {} ({}): {message}",
                    job.asset_id,
                    job.code
                );
                let last_ok = snapshot
                    .fetch_status(job.asset_id)
                    .and_then(|status| status.last_ok_at);
                statuses.push(FetchStatus {
                    asset_id: job.asset_id,
                    last_attempt_at: now,
                    last_ok_at: last_ok,
                    last_error: Some(message),
                });
                outcome.errors += 1;
            }
        }
    }

    let mut rates: Vec<FxRate> = Vec::new();
    for (index, job) in fx_jobs.iter().enumerate() {
        if index > 0 || !jobs.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        match paraige_fetch::exchange_rates(&agent, job) {
            Ok(fetched) => {
                log::info!(
                    "exchange rates: {} from {} to {}: {} rate(s)",
                    job.currency,
                    job.from,
                    job.to,
                    fetched.len()
                );
                rates.extend(fetched);
                outcome.ok += 1;
            }
            Err(error) => {
                // Reported by the alerts when a rate is missing (a currency without any rate,
                // or rates too old).
                log::warn!("exchange rates: {}: {error:#}", job.currency);
                outcome.errors += 1;
            }
        }
    }

    db.write(|conn| {
        paraige_store::prices::upsert_many(conn, &prices)?;
        paraige_store::fx_rates::upsert_many(conn, &rates)?;
        paraige_store::fetch_status::upsert_many(conn, &statuses)?;
        for (asset_id, code) in &resolved {
            paraige_store::assets::set_source_code(conn, *asset_id, code)?;
        }
        Ok(())
    })?;
    Ok(outcome)
}
