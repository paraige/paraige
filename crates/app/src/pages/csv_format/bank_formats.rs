//! Card "Formats CSV" of a bank page: list, enable, edit, test, duplicate, export, delete,
//! import a JSON definition.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, ElementId, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use paraige_core::csv_import::{
    CompiledFormat, CsvFormat, ParseOutput, copy_format_id, parse_text,
};
use paraige_core::ids::BankId;
use paraige_core::model::CsvFormatRecord;

use super::editor::{parsed_rows_table, skipped_list};
use super::{format_error_text, pick_csv_file, read_sample_file};
use crate::app_state;
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::open_sheet;
use crate::ui::mini_table::{flex_col, mini_table, num_col, text_col};
use crate::ui::{feedback, forms, layout, values};

/// Number of import batches made with this format.
fn imports(format_id: &str, cx: &App) -> usize {
    app_state::data(cx)
        .snapshot
        .import_batches
        .iter()
        .filter(|batch| batch.format_id.as_deref() == Some(format_id))
        .count()
}

fn action(id: &'static str, row: i64, label: SharedString, icon: IconName) -> Button {
    Button::new(ElementId::NamedInteger(id.into(), row as u64))
        .label(label)
        .icon(icon)
        .ghost()
        .xsmall()
}

pub fn render_formats_card(bank_id: BankId, cx: &App) -> Div {
    let snapshot = app_state::data(cx).snapshot.clone();
    let records: Vec<CsvFormatRecord> = snapshot
        .csv_formats
        .iter()
        .filter(|record| record.bank_id == bank_id)
        .cloned()
        .collect();
    let rows: Vec<Vec<AnyElement>> = records
        .iter()
        .map(|record| {
            let id = record.id;
            let imports = imports(&record.format_id, cx);
            let updated = record
                .updated_at
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .date();
            let (edit, test, copy, to_export, to_delete) = (
                record.clone(),
                record.clone(),
                record.clone(),
                record.clone(),
                record.clone(),
            );
            let actions = h_flex()
                .gap_0p5()
                .justify_end()
                .flex_wrap()
                .child(
                    action("format-edit", id, tr("admin.edit"), IconName::Settings2).on_click(
                        move |_, _, cx| {
                            app_state::navigate_to(
                                Route::CsvFormatEditor {
                                    bank_id: edit.bank_id,
                                    row_id: Some(edit.id),
                                },
                                cx,
                            )
                        },
                    ),
                )
                .child(
                    action("format-test", id, tr("csv_format.test"), IconName::Play)
                        .on_click(move |_, window, cx| test_file(&test, window, cx)),
                )
                .child(
                    action(
                        "format-copy",
                        id,
                        tr("csv_format.duplicate"),
                        IconName::Plus,
                    )
                    .on_click(move |_, _, cx| duplicate(&copy, cx)),
                )
                .child(
                    action("format-export", id, tr("csv_format.export"), IconName::Copy)
                        .on_click(move |_, _, cx| export(&to_export, cx)),
                )
                .child(
                    action("format-delete", id, tr("admin.delete"), IconName::Trash)
                        .on_click(move |_, window, cx| delete(&to_delete, imports, window, cx)),
                );
            let enabled = record.enabled;
            vec![
                div()
                    .w_full()
                    .truncate()
                    .child(record.format_id.clone())
                    .into_any_element(),
                Checkbox::new(ElementId::NamedInteger("format-enabled".into(), id as u64))
                    .checked(enabled)
                    .on_click(move |checked: &bool, _, cx| {
                        let checked = *checked;
                        app_state::run_write(cx, tr("admin.save_failed"), move |db| {
                            db.write(|conn| {
                                paraige_store::csv_formats::set_enabled(conn, id, checked)
                            })
                        });
                    })
                    .into_any_element(),
                div().child(imports.to_string()).into_any_element(),
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(values::date_text(cx, updated))
                    .into_any_element(),
                actions.into_any_element(),
            ]
        })
        .collect();
    let body = if rows.is_empty() {
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(tr("admin.no_formats"))
    } else {
        mini_table(
            cx,
            &[
                flex_col(tr("admin.format_id")),
                text_col(tr("csv_format.enabled_short"), 60.),
                num_col(tr("admin.col_imports"), 70.),
                text_col(tr("csv_format.updated"), 90.),
                num_col(SharedString::default(), 430.),
            ],
            rows,
            None,
        )
    };
    let buttons = h_flex()
        .gap_2()
        .flex_wrap()
        .child(
            Button::new("format-wizard")
                .label(tr("csv_format.new_wizard"))
                .icon(IconName::Plus)
                .primary()
                .small()
                .on_click(move |_, _, cx| {
                    app_state::navigate_to(
                        Route::CsvFormatWizard {
                            bank_id,
                            sample: None,
                        },
                        cx,
                    )
                }),
        )
        .child(
            Button::new("format-editor")
                .label(tr("csv_format.new_editor"))
                .small()
                .on_click(move |_, _, cx| {
                    app_state::navigate_to(
                        Route::CsvFormatEditor {
                            bank_id,
                            row_id: None,
                        },
                        cx,
                    )
                }),
        )
        .child(
            Button::new("format-import")
                .label(tr("csv_format.import_json"))
                .icon(IconName::FileText)
                .small()
                .on_click(move |_, window, cx| ImportJsonForm::open(bank_id, window, cx)),
        );
    layout::card(
        cx,
        Some(tr("admin.col_csv_formats")),
        v_flex().gap_3().child(body).child(buttons).child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr("csv_format.card_help")),
        ),
    )
}

fn pretty_json(record: &CsvFormatRecord) -> String {
    CsvFormat::from_json(&record.definition_json)
        .map(|format| format.to_json_pretty())
        .unwrap_or_else(|_| record.definition_json.clone())
}

fn export(record: &CsvFormatRecord, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(pretty_json(record)));
    feedback::notify_success(cx, tr("csv_format.copied"));
}

/// A copy "{ID}_COPIE", disabled (it would compete with the original in the detection).
fn duplicate(record: &CsvFormatRecord, cx: &mut App) {
    let Ok(mut format) = CsvFormat::from_json(&record.definition_json) else {
        return;
    };
    let snapshot = app_state::data(cx).snapshot.clone();
    let taken: Vec<&str> = snapshot
        .csv_formats
        .iter()
        .map(|r| r.format_id.as_str())
        .collect();
    format.id = copy_format_id(&record.format_id, &taken);
    let (bank_id, format_id, json) = (record.bank_id, format.id.clone(), format.to_json_pretty());
    app_state::run_write_then(
        cx,
        tr("admin.save_failed"),
        move |db| {
            db.write(|conn| {
                let id = paraige_store::csv_formats::insert(conn, bank_id, &format_id, &json)?;
                paraige_store::csv_formats::set_enabled(conn, id, false)
            })
        },
        |_, cx| feedback::notify_success(cx, tr("csv_format.duplicated")),
    );
}

fn delete(record: &CsvFormatRecord, imports: usize, window: &mut Window, cx: &mut App) {
    let id = record.id;
    let message = if imports > 0 {
        rust_i18n::t!(
            "csv_format.delete_used",
            id = record.format_id,
            count = imports
        )
        .into_owned()
    } else {
        rust_i18n::t!("csv_format.delete_message", id = record.format_id).into_owned()
    };
    feedback::confirm_dialog(
        window,
        cx,
        tr("csv_format.delete_title"),
        message,
        tr("admin.delete"),
        true,
        move |_, cx| {
            app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                db.write(|conn| paraige_store::csv_formats::delete(conn, id))
            });
        },
    );
}

/// "Tester": a file read with this format, nothing saved.
fn test_file(record: &CsvFormatRecord, window: &mut Window, cx: &mut App) {
    let compiled = match CsvFormat::from_json(&record.definition_json)
        .map_err(|error| vec![format!("{error:#}")])
        .and_then(|format| {
            CompiledFormat::new(format).map_err(|errors| {
                errors
                    .iter()
                    .map(|e| format_error_text(e).to_string())
                    .collect()
            })
        }) {
        Ok(compiled) => compiled,
        Err(errors) => {
            feedback::notify_error(cx, errors.join(" · "));
            return;
        }
    };
    let window_handle = window.window_handle();
    let title = record.format_id.clone();
    pick_csv_file(cx, move |path, cx| {
        let Some(sample) = read_sample_file(&path, cx) else {
            return;
        };
        let output = parse_text(&sample.text, sample.encoding, &compiled);
        let view = cx.new(|_| TestResult {
            file: sample.name.clone(),
            encoding: sample.encoding,
            output,
        });
        let _ = window_handle.update(cx, |_, window, cx| {
            window.open_dialog(cx, move |dialog, _, _| {
                dialog
                    .title(SharedString::from(title.clone()))
                    .width(px(980.))
                    .child(view.clone())
            });
        });
    });
}

struct TestResult {
    file: String,
    encoding: &'static str,
    output: ParseOutput,
}

impl Render for TestResult {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} · {} {} · {} · {}",
                        self.file,
                        tr("csv_format.encoding"),
                        self.encoding,
                        rust_i18n::t!("csv_format.rows_ok", count = self.output.rows.len()),
                        rust_i18n::t!("csv_format.rows_skipped", count = self.output.skipped.len()),
                    )),
            )
            .child(
                div()
                    .id("test-rows")
                    .max_h(px(480.))
                    .overflow_y_scroll()
                    .child(parsed_rows_table(cx, &self.output.rows, 500)),
            )
            .child(skipped_list(cx, &self.output.skipped))
    }
}

/// Paste a JSON definition: checked, then added to the bank (enabled).
struct ImportJsonForm {
    bank_id: BankId,
    text: Entity<TextareaState>,
    errors: Vec<SharedString>,
}

impl ImportJsonForm {
    fn open(bank_id: BankId, window: &mut Window, cx: &mut App) {
        let text = cx.new(|cx| TextareaState::new(window, cx));
        let form = cx.new(|_| ImportJsonForm {
            bank_id,
            text,
            errors: Vec::new(),
        });
        open_sheet(tr("csv_format.import_json"), form, window, cx);
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let json = self.text.read(cx).value().to_string();
        let snapshot = app_state::data(cx).snapshot.clone();
        let format = match CsvFormat::from_json(&json) {
            Ok(format) => format,
            Err(error) => {
                self.errors = vec![format!("{error:#}").into()];
                cx.notify();
                return;
            }
        };
        let mut compiled = match CompiledFormat::new(format) {
            Ok(compiled) => compiled,
            Err(errors) => {
                self.errors = errors.iter().map(format_error_text).collect();
                cx.notify();
                return;
            }
        };
        if snapshot
            .csv_formats
            .iter()
            .any(|record| record.format_id == compiled.format.id)
        {
            self.errors = vec![tr("csv_format.id_taken")];
            cx.notify();
            return;
        }
        if let Some(bank) = snapshot.bank(self.bank_id) {
            compiled.format.bank = bank.name.clone();
        }
        let (bank_id, format_id, json) = (
            self.bank_id,
            compiled.format.id.clone(),
            compiled.format.to_json_pretty(),
        );
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| {
                    paraige_store::csv_formats::insert(conn, bank_id, &format_id, &json)
                })
            },
            |_, cx| feedback::notify_success(cx, tr("csv_format.imported")),
        );
        window.close_sheet(cx);
    }
}

impl Render for ImportJsonForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("csv_format.import_help")),
            )
            .child(Textarea::new(&self.text).h(px(360.)));
        for error in &self.errors {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        body.child(forms::form_actions(
            Button::new("import-json")
                .label(tr("csv_format.import"))
                .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
            Button::new("cancel-import")
                .label(tr("common.cancel"))
                .ghost()
                .on_click(|_, window, cx| window.close_sheet(cx)),
        ))
    }
}
