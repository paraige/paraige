//! Backups (RUST/25-distribution.md §2): one a day while the app is used, by hand, and
//! restore (applied at the next start, see `paraige_store::backup::apply_pending_restore`).

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::{App, PathPromptOptions, Window};
use paraige_store::backup;

use crate::app_state::{self, Notice};
use crate::i18n::tr;
use crate::ui::feedback;

/// Checks every hour that today's backup exists (it is made once a day).
pub fn start(cx: &mut App) {
    cx.spawn(async move |cx| {
        // Let the first snapshot load.
        cx.background_executor()
            .timer(Duration::from_secs(10))
            .await;
        loop {
            cx.update(auto_backup);
            cx.background_executor()
                .timer(Duration::from_secs(3600))
                .await;
        }
    })
    .detach();
}

/// Today's automatic backup, if enabled and not made yet; then the old ones are pruned.
fn auto_backup(cx: &mut App) {
    let settings = app_state::settings(cx).clone();
    if !settings.backup_auto {
        return;
    }
    let db = app_state::data(cx).db.clone();
    let keep = settings.backup_keep as usize;
    let today = paraige_core::dates::today();
    let task = cx.background_executor().spawn(async move {
        let path = db.path().to_path_buf();
        db.read(|conn| backup::auto_backup(conn, &path, today, keep))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(Some(file)) => {
                log::info!("automatic backup: {}", file.display());
                let mut settings = app_state::settings(cx).clone();
                settings.backup_last = Some(jiff::Timestamp::now());
                app_state::save_settings(settings, cx);
            }
            Ok(None) => {}
            Err(error) => {
                log::error!("automatic backup failed: {error:#}");
                app_state::push_notice(
                    Notice::error(format!("{} : {error:#}", tr("backup.failed"))),
                    cx,
                );
            }
        });
    })
    .detach();
}

/// "Sauvegarder maintenant…": a copy of the database where the user chooses.
pub fn backup_now(cx: &mut App) {
    let db = app_state::data(cx).db.clone();
    let name = format!(
        "paraige-{}.db",
        jiff::Timestamp::now()
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d-%H%M")
    );
    let folder = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let receiver = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = receiver.await else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            // The dialog already asked whether to replace an existing file.
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
            db.read(|conn| backup::backup_to(conn, &path))
                .map(|()| path)
        });
        let result = task.await;
        cx.update(|cx| match result {
            Ok(path) => feedback::notify_success(
                cx,
                rust_i18n::t!("backup.saved", path = path.display().to_string()).into_owned(),
            ),
            Err(error) => {
                feedback::notify_error(cx, format!("{} : {error:#}", tr("backup.failed")))
            }
        });
    })
    .detach();
}

/// "Restaurer…": choose a backup, check it, confirm, then restart (the database is replaced
/// before it is opened again; the current one is kept in `backups/before-restore-…`).
pub fn restore(window: &mut Window, cx: &mut App) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(tr("backup.choose")),
    });
    let window_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        cx.update(|cx| {
            let key = app_state::data(cx).db.key().cloned();
            if let Err(error) = backup::check_backup_file(&path, key.as_ref()) {
                feedback::notify_error(cx, format!("{} : {error:#}", tr("backup.invalid")));
                return;
            }
            let _ = window_handle.update(cx, |_, window, cx| {
                let message =
                    rust_i18n::t!("backup.restore_message", file = path.display().to_string())
                        .into_owned();
                feedback::confirm_dialog(
                    window,
                    cx,
                    tr("backup.restore_title"),
                    message,
                    tr("backup.restore_confirm"),
                    true,
                    move |_, cx| {
                        let db = app_state::data(cx).db.clone();
                        match backup::stage_restore(db.path(), &path, db.key()) {
                            Ok(()) => crate::restart(cx),
                            Err(error) => feedback::notify_error(
                                cx,
                                format!("{} : {error:#}", tr("backup.invalid")),
                            ),
                        }
                    },
                );
            });
        });
    })
    .detach();
}
