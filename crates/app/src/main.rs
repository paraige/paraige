//! Paraige desktop application (GPUI). Start with `RUST/INDEX.md`.

// Windows: no console window next to the app (release builds; debug builds keep it for the logs).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// GPUI derive macros (`actions!`, `#[derive(IntoElement)]`…) generate `gpui::…` paths:
// this alias makes them resolve through gpui-kit, our only GPUI dependency.
extern crate gpui_kit as gpui;

mod alerts_state;
mod app_state;
mod assets;
mod backups;
mod bank_sync;
mod i18n;
mod logging;
mod nav;
mod pages;
mod paths;
mod price_fetcher;
mod shell;
mod startup_error;
mod themes;
mod ui;
mod unlock;
mod update_check;

use gpui_kit::*;
use paraige_core::settings::Settings;
use paraige_store::Db;
use paraige_store::encryption::{self, DataKey, SystemKeyStore, Unlock};

// Loads `locales/*.yml` at compile time; French is the fallback language.
rust_i18n::i18n!("locales", fallback = "fr");

actions!(
    paraige,
    [
        Quit,
        GoBack,
        ReloadData,
        OpenSettings,
        GoHome,
        GoCashflow,
        GoRecap,
        GoAccounts,
        GoAssets,
        GoTransactions,
        OpenGallery,
        PreviousMonth,
        NextMonth
    ]
);

fn main() {
    logging::init();

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());

            match how_to_start() {
                Ok(Start::Open(key)) => start(key, cx),
                Ok(Start::Locked(path, locked)) => {
                    set_app_menus(cx);
                    unlock::open_window(path, locked, cx);
                }
                Err(error) => show_startup_error(error, cx),
            }
        });
}

/// What the start needs first: nothing, or the key of the encrypted database (RUST/30).
enum Start {
    Open(Option<DataKey>),
    Locked(std::path::PathBuf, unlock::Locked),
}

fn now_stamp() -> String {
    jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S").to_string()
}

/// Applies a pending encryption or decryption (chosen in Settings › Données), then tells
/// whether the database opens by itself (plain, or key in the system keyring).
fn how_to_start() -> anyhow::Result<Start> {
    let path = paraige_store::default_db_path()?;
    if encryption::apply_pending_conversion(&path, &now_stamp(), &SystemKeyStore)? {
        log::info!("database encryption changed");
    }
    Ok(match encryption::how_to_open(&path, &SystemKeyStore)? {
        Unlock::Plain => Start::Open(None),
        Unlock::Key(key) => Start::Open(Some(key)),
        Unlock::NeedPassword(file) => Start::Locked(path, unlock::Locked::Password(file)),
        Unlock::NeedRecovery(file) => Start::Locked(path, unlock::Locked::Recovery(file)),
    })
}

/// Opens the database (with its key when encrypted), then the main window.
pub fn start(key: Option<DataKey>, cx: &mut App) {
    match open_database(key) {
        Ok((db, settings)) => {
            // Theme and language first: the window opens with the right ones.
            app_state::init(db, settings, cx);
            // Before the window: the sidebar shows the alerts badge, which reads both.
            update_check::start(cx);
            alerts_state::start(cx);
            set_app_menus(cx);
            open_main_window(cx);
            app_state::reload_snapshot(cx);
            price_fetcher::start_scheduler(cx);
            backups::start(cx);
            move_secrets_to_keyring(cx);
        }
        Err(error) => show_startup_error(error, cx),
    }
}

/// API keys and Enable Banking key still in clear in `local.json` go to the system keyring
/// (RUST/32), in the background: the keyring may ask the user on macOS. Said once, when done.
fn move_secrets_to_keyring(cx: &mut App) {
    let task = cx.background_executor().spawn(async {
        paraige_store::local_config::default_path()
            .and_then(|path| paraige_store::local_config::move_secrets_to_keyring(&path))
    });
    cx.spawn(async move |cx| match task.await {
        Ok(true) => {
            log::info!("secrets moved to the system keyring");
            cx.update(|cx| {
                app_state::push_notice(app_state::Notice::success(i18n::tr("secrets.moved")), cx)
            });
        }
        Ok(false) => {}
        Err(error) => log::warn!("secrets left in local.json: {error:#}"),
    })
    .detach();
}

/// Restarts Paraige (after a restore, an encryption change, to lock it). macOS reopens the app
/// through `open`, which drops the environment: with `PARAIGE_DB_PATH` (tests, demos) that would
/// reopen the default database. Then Paraige relaunches itself, its environment kept.
pub fn restart(cx: &mut App) {
    if !cfg!(target_os = "macos") || std::env::var_os("PARAIGE_DB_PATH").is_none() {
        return cx.restart();
    }
    let relaunch = std::env::current_exe().and_then(|exe| {
        std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; exec \"$1\"")
            .arg(std::process::id().to_string())
            .arg(exe)
            .spawn()
    });
    match relaunch {
        Ok(_) => cx.quit(),
        Err(error) => log::error!("cannot restart: {error}"),
    }
}

fn show_startup_error(error: anyhow::Error, cx: &mut App) {
    log::error!("cannot open the database: {error:#}");
    set_app_menus(cx);
    open_startup_error_window(format!("{error:#}"), cx);
}

/// Opens the database (creating it if needed) and reads the stored preferences.
fn open_database(key: Option<DataKey>) -> anyhow::Result<(Db, Settings)> {
    let path = paraige_store::default_db_path()?;
    // A backup chosen in Settings › Données replaces the database before it is opened.
    paraige_store::backup::apply_pending_restore(&path, &now_stamp(), key.as_ref())?;
    let db = Db::open_with_key(&path, key)?;
    // The plain copy kept while encrypting is deleted once the encrypted database has opened.
    encryption::finish_conversion(&path);
    let pairs = db.read(paraige_store::settings::load_all)?;
    let settings = Settings::from_pairs(&pairs);
    if let Err(error) =
        encryption::remember_appearance(&path, settings.locale.code(), settings.theme.code())
    {
        log::warn!("cannot note the appearance in the key file: {error:#}");
    }
    Ok((db, settings))
}

pub fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1440.), px(900.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Paraige".into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(1100.), px(700.))),
        ..Default::default()
    }
}

fn open_main_window(cx: &mut App) {
    let opened = gpui_kit::open_window(window_options(cx), cx, |window, cx| {
        cx.new(|cx| shell::Shell::new(window, cx))
    });
    after_window_opened(opened, cx);
}

/// Shown instead of the main window when the database cannot be opened.
fn open_startup_error_window(message: String, cx: &mut App) {
    // Where the database is expected (honours PARAIGE_DB_PATH).
    let path = paraige_store::default_db_path()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let opened = gpui_kit::open_window(window_options(cx), cx, move |_, cx| {
        cx.new(|_| startup_error::StartupError {
            path: path.into(),
            message: message.into(),
        })
    });
    after_window_opened(opened, cx);
}

/// Waits for a window to open (opening is asynchronous since gpui-kit 0.13): brings the app to the
/// front once it is shown, quits if it could not be opened.
pub fn after_window_opened<V: 'static>(
    opened: Task<anyhow::Result<(AnyWindowHandle, Entity<V>)>>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| match opened {
            Ok(_) => {
                log::info!("main window opened");
                cx.activate(true);
            }
            Err(error) => {
                log::error!("failed to open the main window: {error:#}");
                cx.quit();
            }
        });
    })
    .detach();
}

/// A shortcut with the main modifier: ⌘ on macOS, Ctrl on Windows and Linux. GPUI's `cmd-` is
/// the Windows / Super key outside macOS, and `KeyBinding::new` does not accept `secondary-`.
macro_rules! primary {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

/// Global keyboard shortcuts (see RUST/00-architecture.md §7.3).
fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(primary!("q"), Quit, None),
        KeyBinding::new(primary!("["), GoBack, None),
        KeyBinding::new(primary!("r"), ReloadData, None),
        KeyBinding::new(primary!(","), OpenSettings, None),
        KeyBinding::new(primary!("1"), GoHome, None),
        KeyBinding::new(primary!("2"), GoCashflow, None),
        KeyBinding::new(primary!("3"), GoRecap, None),
        KeyBinding::new(primary!("4"), GoAccounts, None),
        KeyBinding::new(primary!("5"), GoAssets, None),
        KeyBinding::new(primary!("6"), GoTransactions, None),
    ]);
    // Month navigation, only on the pages that declare the "Cashflow" key context (arrows keep
    // their usual meaning in text fields).
    cx.bind_keys([
        KeyBinding::new("left", PreviousMonth, Some("Cashflow")),
        KeyBinding::new("right", NextMonth, Some("Cashflow")),
    ]);
    if cfg!(debug_assertions) {
        cx.bind_keys([KeyBinding::new(primary!("shift-g"), OpenGallery, None)]);
    }
}

/// macOS application menu. Called again when the language changes.
pub fn set_app_menus(cx: &mut App) {
    cx.set_menus([Menu::new("Paraige").items([
        MenuItem::action(i18n::tr("menu.settings"), OpenSettings),
        MenuItem::separator(),
        MenuItem::action(i18n::tr("menu.quit"), Quit),
    ])]);
}
