//! Mouvements › Import (RUST/21-import.md): the statements of the watched folder, with the
//! format detected; the imports already made, which can be undone.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, ExternalPaths, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, Styled as _, Subscription, Window,
    div, px,
};
use paraige_core::csv_import::{CompiledFormat, CsvFormat, detect_format};
use paraige_core::ids::{BankId, CsvFormatRowId};
use paraige_core::import::{already_imported, file_sha1};
use paraige_core::model::ImportBatch;
use paraige_core::snapshot::Snapshot;
use paraige_core::statement::StatementKind;

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::mini_table::{flex_col, mini_table, mini_table_clickable, num_col, text_col};
use crate::ui::{feedback, layout, values};

/// The enabled formats, compiled, with their bank (formats that do not compile are left out).
pub fn enabled_formats(s: &Snapshot) -> Vec<(CsvFormatRowId, BankId, Arc<CompiledFormat>)> {
    s.csv_formats
        .iter()
        .filter(|record| record.enabled)
        .filter_map(|record| {
            let format = CsvFormat::from_json(&record.definition_json).ok()?;
            let compiled = CompiledFormat::new(format).ok()?;
            Some((record.id, record.bank_id, Arc::new(compiled)))
        })
        .collect()
}

/// A CSV file of the folder.
#[derive(Debug, Clone)]
struct FileEntry {
    path: PathBuf,
    name: String,
    /// Sub-folder, relative to the watched folder ("" at its root).
    folder: String,
    modified: Option<paraige_core::Date>,
    already_imported: bool,
    /// Detected format: (bank, format id).
    detected: Option<(BankId, String)>,
    /// An OFX or QIF statement (no CSV format needed).
    statement: Option<StatementKind>,
}

/// Extensions of the statements Paraige reads: CSV, OFX (QFX), QIF.
const STATEMENT_EXTENSIONS: [&str; 4] = ["csv", "ofx", "qfx", "qif"];

/// Every statement file (`*.csv`, `*.ofx`, `*.qfx`, `*.qif`) under `dir` (hidden folders
/// skipped), sorted by path.
pub fn import_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if hidden {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ext| {
                STATEMENT_EXTENSIONS
                    .iter()
                    .any(|known| ext.eq_ignore_ascii_case(known))
            }) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Reads and recognizes every file of the folder (background thread).
fn scan(dir: &Path, s: &Snapshot) -> Vec<FileEntry> {
    let formats = enabled_formats(s);
    let candidates: Vec<(CsvFormatRowId, &CompiledFormat)> = formats
        .iter()
        .map(|(id, _, format)| (*id, format.as_ref()))
        .collect();
    import_files(dir)
        .into_iter()
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            let name = path.file_name()?.to_string_lossy().into_owned();
            let folder = path
                .parent()
                .and_then(|parent| parent.strip_prefix(dir).ok())
                .map(|rel| rel.to_string_lossy().into_owned())
                .unwrap_or_default();
            let modified = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| jiff::Timestamp::try_from(time).ok())
                .map(|ts| ts.to_zoned_datetime(jiff::tz::TimeZone::system()).date());
            let already = already_imported(s, &file_sha1(&bytes), &name).is_some();
            let statement = paraige_core::statement::detect(&bytes);
            let detected = if already || statement.is_some() {
                None
            } else {
                detect_format(&bytes, &candidates).best.and_then(|row| {
                    let (_, bank, format) = formats.iter().find(|(id, _, _)| *id == row)?;
                    Some((*bank, format.format.id.clone()))
                })
            };
            Some(FileEntry {
                path,
                name,
                folder,
                modified,
                already_imported: already,
                detected,
                statement,
            })
        })
        .collect()
}

pub struct ImportPage {
    files: Vec<FileEntry>,
    scanning: bool,
    scan_requests: u64,
    show_done: bool,
    key: ViewKey,
    _data: Subscription,
}

impl ImportPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = ImportPage {
            files: Vec::new(),
            scanning: false,
            scan_requests: 0,
            show_done: false,
            key: app_state::view_key(cx),
            _data: cx.observe_global_in::<AppData>(window, |this: &mut Self, _, cx| {
                // New snapshot (import made or undone, format added…): scan again.
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    this.start_scan(cx);
                }
                cx.notify();
            }),
        };
        page.start_scan(cx);
        page
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = app_state::settings(cx).import_dir.clone() else {
            self.files.clear();
            return;
        };
        self.scanning = true;
        self.scan_requests += 1;
        let request = self.scan_requests;
        let snapshot = app_state::data(cx).snapshot.clone();
        let task = cx
            .background_executor()
            .spawn(async move { scan(Path::new(&dir), &snapshot) });
        cx.spawn(async move |this, cx| {
            let files = task.await;
            let _ = this.update(cx, |this, cx| {
                if request == this.scan_requests {
                    this.files = files;
                    this.scanning = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn render_to_import(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let files: Vec<&FileEntry> = self.files.iter().filter(|f| !f.already_imported).collect();
        let title = rust_i18n::t!("import.to_import", count = files.len()).into_owned();
        if files.is_empty() {
            let text = if self.scanning {
                tr("import.scanning")
            } else {
                tr("import.nothing")
            };
            return layout::card(
                cx,
                Some(title.into()),
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            );
        }
        let paths: Vec<PathBuf> = files.iter().map(|file| file.path.clone()).collect();
        let rows: Vec<Vec<AnyElement>> = files
            .iter()
            .map(|file| {
                let format = match (&file.detected, file.statement) {
                    (_, Some(kind)) => div().child(kind.label()),
                    (Some((bank, format_id)), None) => {
                        let bank = snapshot
                            .bank(*bank)
                            .map(|bank| bank.name.clone())
                            .unwrap_or_default();
                        div().child(format!("{bank} · {format_id}"))
                    }
                    (None, None) => div()
                        .text_color(cx.theme().warning)
                        .child(tr("import.unknown_format")),
                };
                vec![
                    div().truncate().child(file.name.clone()).into_any_element(),
                    div()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(if file.folder.is_empty() {
                            ".".to_string()
                        } else {
                            file.folder.clone()
                        })
                        .into_any_element(),
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            file.modified
                                .map(|date| values::date_text(cx, date))
                                .unwrap_or_default(),
                        )
                        .into_any_element(),
                    format.truncate().into_any_element(),
                ]
            })
            .collect();
        layout::card(
            cx,
            Some(title.into()),
            mini_table_clickable(
                cx,
                "import-file",
                &[
                    flex_col(tr("import.file")),
                    text_col(tr("import.folder"), 140.),
                    text_col(tr("import.modified"), 90.),
                    text_col(tr("import.format"), 300.),
                ],
                rows,
                move |index, _, cx| {
                    app_state::navigate_to(
                        Route::ImportPreview {
                            path: paths[index].clone(),
                        },
                        cx,
                    )
                },
            ),
        )
    }

    fn render_done(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let batches: Vec<&ImportBatch> = snapshot.import_batches.iter().collect();
        let page = cx.entity().downgrade();
        let toggle = move |_: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |this, cx| {
                this.show_done = !this.show_done;
                cx.notify();
            });
        };
        let rows: Vec<Vec<AnyElement>> = batches
            .iter()
            .map(|batch| {
                let date = batch
                    .imported_at
                    .to_zoned_datetime(jiff::tz::TimeZone::system())
                    .date();
                let account = batch
                    .account_id
                    .map(|id| snapshot.account_label(id))
                    .unwrap_or_else(|| "—".to_string());
                // Imports made by Paraige from a file (not the Kotlin app's).
                let undo: AnyElement = if ["csv", "ofx", "qif"].contains(&batch.source.as_str()) {
                    let batch = (*batch).clone();
                    Button::new(ElementId::NamedInteger(
                        "undo-import".into(),
                        batch.id as u64,
                    ))
                    .label(tr("import.undo"))
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| confirm_undo(&batch, window, cx))
                    .into_any_element()
                } else if batch.source == "legacy" {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("import.legacy"))
                        .into_any_element()
                } else {
                    div().into_any_element()
                };
                // A bank sync has no file: its row says where it comes from.
                let file = match &batch.file_name {
                    Some(name) => name.clone(),
                    None if batch.source == "enablebanking" => tr("bank_sync.title").to_string(),
                    None => String::new(),
                };
                vec![
                    div().truncate().child(file).into_any_element(),
                    div().child(values::date_text(cx, date)).into_any_element(),
                    div().truncate().child(account).into_any_element(),
                    div().child(batch.tx_count.to_string()).into_any_element(),
                    div()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(batch.format_id.clone().unwrap_or_default())
                        .into_any_element(),
                    undo,
                ]
            })
            .collect();
        let body = mini_table(
            cx,
            &[
                flex_col(tr("import.file")),
                text_col(tr("import.imported_on"), 90.),
                text_col(tr("accounts.account"), 220.),
                num_col(tr("import.tx_count"), 90.),
                text_col(tr("import.format"), 220.),
                num_col(SharedString::default(), 130.),
            ],
            rows,
            None,
        );
        layout::collapsible_card(
            cx,
            "imports-done",
            rust_i18n::t!("import.done", count = batches.len()).into_owned(),
            self.show_done,
            toggle,
            None,
            body,
        )
    }
}

/// "Supprimer les 42 mouvements et 1 solde importés depuis X le 12/11 ?"
fn confirm_undo(batch: &ImportBatch, window: &mut Window, cx: &mut App) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let tx_count = snapshot
        .txs
        .all()
        .iter()
        .filter(|tx| tx.import_batch_id == Some(batch.id))
        .count();
    let balance_count = batch
        .account_id
        .map(|account| {
            snapshot
                .balances_of(account)
                .iter()
                .filter(|point| point.import_batch_id == Some(batch.id))
                .count()
        })
        .unwrap_or(0);
    let date = batch
        .imported_at
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .date();
    let message = rust_i18n::t!(
        "import.undo_message",
        tx = tx_count,
        balances = balance_count,
        file = batch.file_name.clone().unwrap_or_default(),
        date = values::date_text(cx, date)
    )
    .into_owned();
    let id = batch.id;
    feedback::confirm_dialog(
        window,
        cx,
        tr("import.undo_title"),
        message,
        tr("import.undo_confirm"),
        true,
        move |_, cx| {
            app_state::run_write_then(
                cx,
                tr("import.undo_failed"),
                move |db| db.write(|conn| paraige_store::imports::undo_import(conn, id)),
                |count, cx| {
                    feedback::notify_success(
                        cx,
                        rust_i18n::t!("import.undone", count = count).into_owned(),
                    )
                },
            );
        },
    );
}

/// Asks for the watched folder and saves it.
pub fn choose_folder(cx: &mut App) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(tr("import.choose_folder")),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        if let Some(path) = paths.into_iter().next() {
            cx.update(|cx| {
                let mut settings = app_state::settings(cx).clone();
                settings.import_dir = Some(path.to_string_lossy().into_owned());
                app_state::save_settings(settings, cx);
            });
        }
    })
    .detach();
}

/// Any CSV file, even outside the folder: opens its preview.
fn import_one_file(cx: &mut App) {
    crate::pages::csv_format::pick_csv_file(cx, |path, cx| {
        app_state::navigate_to(Route::ImportPreview { path }, cx)
    });
}

impl Render for ImportPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = app_state::settings(cx).import_dir.clone();
        let actions = h_flex()
            .gap_2()
            .items_center()
            .children(dir.as_ref().map(|dir| {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .max_w(px(360.))
                    .truncate()
                    .child(format!("{} {dir}", tr("import.folder_label")))
            }))
            // No folder yet: the page itself offers to choose one, "Change folder" would be odd.
            .children(dir.is_some().then(|| {
                Button::new("import-change-folder")
                    .label(tr("import.change_folder"))
                    .small()
                    .on_click(|_, _, cx| choose_folder(cx))
            }))
            .children(dir.is_some().then(|| {
                Button::new("import-refresh")
                    .icon(IconName::RefreshCw)
                    .small()
                    .disabled(self.scanning)
                    .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx)))
            }))
            .children(crate::bank_sync::sync_all_button(cx))
            .child(
                Button::new("import-file")
                    .label(tr("import.one_file"))
                    .icon(IconName::FolderOpen)
                    .primary()
                    .small()
                    .on_click(|_, _, cx| import_one_file(cx)),
            );
        let content = if dir.is_none() {
            v_flex().child(feedback::empty_state(
                cx,
                IconName::FolderOpen,
                tr("import.no_folder"),
                tr("import.no_folder_text"),
                Some(
                    Button::new("import-choose-folder")
                        .label(tr("import.choose_folder"))
                        .primary()
                        .on_click(|_, _, cx| choose_folder(cx)),
                ),
            ))
        } else {
            v_flex()
                .gap_4()
                .child(self.render_to_import(cx))
                .child(self.render_done(cx))
        };
        let content = content.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr("import.drop_help")),
        );
        div()
            .id("import-page")
            .size_full()
            .child(layout::page(cx, tr("nav.import"), actions, content))
            .on_drop(|paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    app_state::navigate_to(Route::ImportPreview { path: path.clone() }, cx);
                }
            })
    }
}
