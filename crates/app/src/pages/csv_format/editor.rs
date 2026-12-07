//! The format page: editor (every section, live preview) or wizard (`step`: the same state,
//! shown step by step, see `wizard.rs`).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, ExternalPaths, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use paraige_core::csv_import::{
    ColumnRole, Columns, CompiledFormat, CsvFormat, RoleError, RowFilter, RowTransform,
    columns_from_roles, fill_hints, guess_column_roles, guess_format, guess_rules, read_sample,
    roles_from_columns, suggest_format_id,
};
use paraige_core::ids::{BankId, CsvFormatRowId};
use paraige_core::model::CsvFormatRecord;

use super::fields::Fields;
use super::{DraftPreview, SampleFile, column_label, format_error_text, role_color};
use crate::app_state::{self, AppData, Notice};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::mini_table::{flex_col, mini_table, num_col, text_col};
use crate::ui::{feedback, layout, values};

/// Analysed rows shown in the preview (the counts cover the whole file).
const PREVIEW_ROWS: usize = 100;
/// Skipped rows listed in the preview.
const SKIPPED_ROWS: usize = 20;

pub struct CsvFormatPage {
    pub(super) bank_id: BankId,
    pub(super) row_id: Option<CsvFormatRowId>,
    pub(super) enabled: bool,
    pub(super) format: CsvFormat,
    /// Amount in two columns (debit / credit) rather than one signed column.
    pub(super) debit_credit: bool,
    /// JSON and state when opened (or saved): unsaved changes are compared to it.
    saved: (String, bool),
    pub(super) sample: Option<SampleFile>,
    pub(super) preview: DraftPreview,
    /// `Some(1..=5)` in the wizard.
    pub(super) step: Option<usize>,
    /// Wizard: role of each column of the sample.
    pub(super) roles: Vec<ColumnRole>,
    pub(super) role_error: Option<RoleError>,
    pub(super) fields: Fields,
    /// The bank (and the format) have been read from the snapshot.
    loaded: bool,
    /// Sample to load once the page is ready (wizard opened from the import).
    initial_sample: Option<std::path::PathBuf>,
    /// Wizard opened from the import of this file: saving (or leaving) goes back to it, so the
    /// file is imported with the new format without being chosen again.
    return_to_import: Option<std::path::PathBuf>,
    _data: Subscription,
}

/// A new format for `bank_name`: one signed amount column, the filters and transforms of all
/// existing formats.
fn new_format(bank_name: &str, cx: &App) -> CsvFormat {
    let snapshot = &app_state::data(cx).snapshot;
    let taken: Vec<&str> = snapshot
        .csv_formats
        .iter()
        .map(|record| record.format_id.as_str())
        .collect();
    CsvFormat {
        id: suggest_format_id(bank_name, &taken),
        bank: bank_name.to_string(),
        csv: Default::default(),
        fixed_currency: None,
        columns: Columns {
            booking_date_idx: 0,
            description_idx: 1,
            value_date_idx: None,
            currency_idx: None,
            amount_idx: Some(2),
            credit_idx: None,
            debit_idx: None,
            balance_idx: None,
            operation_type_idx: None,
        },
        rules: Default::default(),
        filters: vec![RowFilter::AmountNonZero],
        transforms: vec![RowTransform::NormalizeWhitespace],
        hints: Default::default(),
        balance_mode: Default::default(),
    }
}

impl CsvFormatPage {
    /// The editor, on an existing format (`row_id`) or a new one.
    pub fn editor(
        bank_id: BankId,
        row_id: Option<CsvFormatRowId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::create(bank_id, row_id, None, window, cx)
    }

    /// The wizard, for a new format (from `sample` if given: the import of an unknown file).
    pub fn wizard(
        bank_id: BankId,
        sample: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut page = Self::create(bank_id, None, Some(1), window, cx);
        page.return_to_import = sample.clone();
        page.initial_sample = sample;
        if page.loaded {
            page.load_initial_sample(window, cx);
        }
        page
    }

    fn create(
        bank_id: BankId,
        row_id: Option<CsvFormatRowId>,
        step: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let format = new_format("", cx);
        let fields = Fields::build(&format, &[], &[], window, cx);
        let mut page = CsvFormatPage {
            bank_id,
            row_id,
            enabled: true,
            debit_credit: false,
            saved: (format.to_json_pretty(), true),
            format,
            sample: None,
            preview: DraftPreview::default(),
            step,
            roles: Vec::new(),
            role_error: None,
            fields,
            loaded: false,
            initial_sample: None,
            return_to_import: None,
            // The snapshot may still be loading (start page): the format is read when it comes.
            _data: cx.observe_global_in::<AppData>(window, |page, window, cx| {
                if !page.loaded {
                    page.load(window, cx);
                }
                cx.notify();
            }),
        };
        page.load(window, cx);
        page
    }

    /// Reads the format (or starts a new one) once the bank is in the snapshot.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let Some(bank) = snapshot.bank(self.bank_id) else {
            return;
        };
        let (format, enabled) = match self.row_id {
            Some(id) => {
                let Some(record) = snapshot.csv_formats.iter().find(|r| r.id == id) else {
                    return;
                };
                match CsvFormat::from_json(&record.definition_json) {
                    Ok(format) => (format, record.enabled),
                    Err(error) => {
                        app_state::push_notice(Notice::error(format!("{error:#}")), cx);
                        (new_format(&bank.name, cx), record.enabled)
                    }
                }
            }
            None => (new_format(&bank.name, cx), true),
        };
        self.loaded = true;
        self.debit_credit = format.columns.amount_idx.is_none();
        self.saved = (format.to_json_pretty(), enabled);
        self.format = format;
        self.enabled = enabled;
        self.rebuild_fields(window, cx);
        self.preview = DraftPreview::compute(&self.format, None);
        // Debug builds: a sample file given at start (visual checks, tools/screenshot.sh).
        #[cfg(debug_assertions)]
        if let Ok(path) = std::env::var("PARAIGE_START_SAMPLE")
            && let Ok(sample) = SampleFile::read(std::path::Path::new(&path))
        {
            self.load_sample(sample, window, cx);
        }
        self.load_initial_sample(window, cx);
    }

    fn load_initial_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.initial_sample.take()
            && let Some(sample) = super::read_sample_file(&path, cx)
        {
            self.load_sample(sample, window, cx);
        }
    }

    /// The format changed: new preview.
    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        self.preview = DraftPreview::compute(&self.format, self.sample.as_ref());
        cx.notify();
    }

    /// Recreates every field from the format (labels of the sample's columns included).
    pub(super) fn rebuild_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self
            .sample
            .as_ref()
            .map(|sample| read_sample(&sample.text, &self.format.csv, 50));
        let header = raw.as_ref().and_then(|raw| raw.header.as_deref());
        let width = raw
            .as_ref()
            .map(|raw| {
                raw.rows
                    .iter()
                    .map(|row| row.cells.len())
                    .chain(header.map(<[String]>::len))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let c = &self.format.columns;
        let used = [
            Some(c.booking_date_idx),
            Some(c.description_idx),
            c.value_date_idx,
            c.currency_idx,
            c.amount_idx,
            c.credit_idx,
            c.debit_idx,
            c.balance_idx,
            c.operation_type_idx,
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(0);
        // Without a sample, room for a few more columns than the format uses.
        let width = width
            .max(used + 1)
            .max(if raw.is_some() { 0 } else { used + 4 });
        let labels: Vec<String> = (0..width).map(|i| column_label(i, header)).collect();
        if self.step.is_some() && self.roles.len() != width {
            self.roles.resize(width, ColumnRole::Ignore);
        }
        self.fields = Fields::build(&self.format, &labels, &self.roles, window, cx);
    }

    pub(super) fn set_debit_credit(&mut self, debit_credit: bool) {
        self.debit_credit = debit_credit;
        let columns = &mut self.format.columns;
        if debit_credit {
            columns.debit_idx = columns.amount_idx.take();
        } else {
            columns.amount_idx = columns.debit_idx.take().or(columns.credit_idx);
            columns.credit_idx = None;
        }
    }

    /// Loads a sample file. In the wizard, everything is guessed from it.
    pub(super) fn load_sample(
        &mut self,
        sample: SampleFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.step.is_some() {
            let guess = guess_format(&sample.text, &self.format.id, &self.format.bank);
            self.format = guess.format;
            self.roles = guess.roles;
            self.role_error = guess.columns_error;
            self.debit_credit = self.format.columns.amount_idx.is_none();
        }
        self.sample = Some(sample);
        self.rebuild_fields(window, cx);
        self.changed(cx);
    }

    /// Wizard: the reading of the file changed (delimiter, header): roles guessed again.
    pub(super) fn guess_columns_again(&mut self) {
        let Some(sample) = &self.sample else {
            return;
        };
        let table = read_sample(&sample.text, &self.format.csv, 50);
        self.roles = guess_column_roles(&table);
        self.apply_roles(&table);
    }

    /// Wizard step 2: a role chosen for a column.
    pub(super) fn set_role(
        &mut self,
        column: usize,
        role: ColumnRole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if column >= self.roles.len() {
            return;
        }
        // A role belongs to one column: the previous holder loses it.
        if role != ColumnRole::Ignore {
            for other in self.roles.iter_mut() {
                if *other == role {
                    *other = ColumnRole::Ignore;
                }
            }
        }
        self.roles[column] = role;
        if let Some(sample) = &self.sample {
            let table = read_sample(&sample.text, &self.format.csv, 50);
            self.apply_roles(&table);
        }
        self.rebuild_fields(window, cx);
        self.changed(cx);
    }

    /// Roles -> columns, then dates and numbers guessed from the chosen columns.
    fn apply_roles(&mut self, table: &paraige_core::csv_import::RawTable) {
        match columns_from_roles(&self.roles) {
            Ok(columns) => {
                self.role_error = None;
                guess_rules(table, &columns, &mut self.format);
                self.debit_credit = columns.amount_idx.is_none();
                self.format.columns = columns;
            }
            Err(error) => self.role_error = Some(error),
        }
        fill_hints(table, &mut self.format);
    }

    /// Roles of the sample's columns for the colours of the raw preview.
    fn preview_roles(&self, width: usize) -> Vec<ColumnRole> {
        if self.step.is_some() && !self.roles.is_empty() {
            self.roles.clone()
        } else {
            roles_from_columns(&self.format.columns, width)
        }
    }

    pub(super) fn is_dirty(&self) -> bool {
        (self.format.to_json_pretty(), self.enabled) != self.saved
    }

    /// The id is taken by another format.
    pub(super) fn id_error(&self, cx: &App) -> Option<SharedString> {
        let snapshot = &app_state::data(cx).snapshot;
        snapshot
            .csv_formats
            .iter()
            .any(|record| record.format_id == self.format.id && Some(record.id) != self.row_id)
            .then(|| tr("csv_format.id_taken"))
    }

    pub(super) fn can_save(&self, cx: &App) -> bool {
        self.preview.errors.is_empty() && self.id_error(cx).is_none()
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        if let Some(bank) = snapshot.bank(self.bank_id) {
            self.format.bank = bank.name.clone();
        }
        let Ok(compiled) = CompiledFormat::new(self.format.clone()) else {
            return;
        };
        let json = compiled.format.to_json_pretty();
        let (bank_id, row_id, enabled) = (self.bank_id, self.row_id, self.enabled);
        let format_id = compiled.format.id.clone();
        let after_save = self.leave_route();
        let existing =
            row_id.and_then(|id| snapshot.csv_formats.iter().find(|r| r.id == id).cloned());
        self.saved = (json.clone(), enabled);
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match existing {
                    Some(record) => {
                        let id = record.id;
                        paraige_store::csv_formats::update(
                            conn,
                            &CsvFormatRecord {
                                bank_id,
                                format_id,
                                definition_json: json,
                                enabled,
                                ..record
                            },
                        )?;
                        Ok(id)
                    }
                    None => {
                        let id =
                            paraige_store::csv_formats::insert(conn, bank_id, &format_id, &json)?;
                        if !enabled {
                            paraige_store::csv_formats::set_enabled(conn, id, false)?;
                        }
                        Ok(id)
                    }
                })
            },
            move |_, cx| {
                feedback::notify_success(cx, tr("csv_format.saved"));
                app_state::navigate_to(after_save, cx);
            },
        );
    }

    /// Where saving or leaving goes: the import of the sample file when the wizard was opened
    /// from it, otherwise the bank page.
    fn leave_route(&self) -> Route {
        match &self.return_to_import {
            Some(path) => Route::ImportPreview { path: path.clone() },
            None => Route::AdminBankDetail { id: self.bank_id },
        }
    }

    /// Back to the bank page (or to the import), after confirmation if there are unsaved changes.
    pub(super) fn leave(&self, window: &mut Window, cx: &mut App) {
        let route = self.leave_route();
        if !self.is_dirty() {
            app_state::navigate_to(route, cx);
            return;
        }
        feedback::confirm_dialog(
            window,
            cx,
            tr("csv_format.leave_title"),
            tr("csv_format.leave_message"),
            tr("csv_format.leave_confirm"),
            true,
            move |_, cx| app_state::navigate_to(route.clone(), cx),
        );
    }

    fn show_json(&self, window: &mut Window, cx: &mut App) {
        let json: SharedString = self.format.to_json_pretty().into();
        window.open_dialog(cx, move |dialog, _, cx| {
            let copied = json.clone();
            dialog
                .title(tr("csv_format.json"))
                .width(px(720.))
                .child(
                    div()
                        .id("format-json")
                        .max_h(px(520.))
                        .overflow_y_scroll()
                        .p_2()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .font_family("Menlo")
                        .text_xs()
                        .child(json.clone()),
                )
                .footer(
                    h_flex().justify_end().child(
                        Button::new("copy-json")
                            .label(tr("csv_format.copy"))
                            .icon(IconName::Copy)
                            .small()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copied.to_string(),
                                ));
                                feedback::notify_success(cx, tr("csv_format.copied"));
                            }),
                    ),
                )
        });
    }

    /// "Choisir un fichier…", its name and encoding.
    pub(super) fn sample_bar(&self, cx: &mut Context<Self>) -> Div {
        let page = cx.entity().downgrade();
        let choose = Button::new("choose-sample")
            .label(tr("csv_format.choose_file"))
            .icon(IconName::FolderOpen)
            .small()
            .on_click(move |_, window, cx| {
                let page = page.clone();
                let window_handle = window.window_handle();
                super::pick_csv_file(cx, move |path, cx| {
                    let Some(sample) = super::read_sample_file(&path, cx) else {
                        return;
                    };
                    let _ = window_handle.update(cx, |_, window, cx| {
                        let _ = page.update(cx, |page, cx| page.load_sample(sample, window, cx));
                    });
                });
            });
        let info = match &self.sample {
            Some(sample) => format!(
                "{} · {} {}",
                sample.name,
                tr("csv_format.encoding"),
                sample.encoding
            ),
            None => tr("csv_format.no_sample").to_string(),
        };
        h_flex().gap_3().items_center().child(choose).child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(info),
        )
    }

    /// The first raw lines, columns numbered and coloured by role.
    pub(super) fn raw_table(&self, cx: &App) -> Option<AnyElement> {
        let raw = self.preview.raw.as_ref()?;
        let width = raw
            .rows
            .iter()
            .map(|row| row.cells.len())
            .chain(raw.header.as_ref().map(Vec::len))
            .max()
            .unwrap_or(0);
        let roles = self.preview_roles(width);
        let cell = |text: String, role: ColumnRole, bold: bool| {
            let mut cell = div()
                .w(px(120.))
                .flex_none()
                .px_1()
                .truncate()
                .text_xs()
                .child(text);
            if let Some(color) = role_color(role, cx) {
                cell = cell.bg(color.opacity(0.15));
            }
            if bold {
                cell = cell.font_weight(gpui_kit::FontWeight::SEMIBOLD);
            }
            cell
        };
        let role_of = |column: usize| roles.get(column).copied().unwrap_or(ColumnRole::Ignore);
        let mut table = v_flex().gap_0p5();
        let mut numbers = h_flex().gap_0p5();
        for column in 0..width {
            let role = role_of(column);
            let label = if role == ColumnRole::Ignore {
                column.to_string()
            } else {
                format!("{column} · {}", tr(role.i18n_key()))
            };
            numbers = numbers.child(cell(label, role, true));
        }
        table = table.child(numbers);
        if let Some(header) = &raw.header {
            let mut row = h_flex().gap_0p5();
            for column in 0..width {
                let name = header.get(column).cloned().unwrap_or_default();
                row = row.child(cell(name, role_of(column), true));
            }
            table = table.child(row);
        }
        for raw_row in &raw.rows {
            let mut row = h_flex().gap_0p5();
            for column in 0..width {
                let text = raw_row.cell(column).unwrap_or("").to_string();
                row = row.child(cell(text, role_of(column), false));
            }
            table = table.child(row);
        }
        Some(
            div()
                .id("raw-preview")
                .overflow_x_scroll()
                .child(table)
                .into_any_element(),
        )
    }

    /// Format errors, analysed rows and skipped rows.
    pub(super) fn analysed(&self, cx: &App) -> Div {
        let mut body = v_flex().gap_3();
        if !self.preview.errors.is_empty() {
            let mut errors = v_flex().gap_1();
            for error in &self.preview.errors {
                errors = errors.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(format_error_text(error)),
                );
            }
            body = body.child(errors);
        }
        let Some(output) = &self.preview.output else {
            if self.sample.is_none() {
                body = body.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("csv_format.preview_help")),
                );
            }
            return body;
        };
        body = body.child(
            h_flex()
                .gap_3()
                .text_sm()
                .child(div().text_color(cx.theme().success).child(
                    rust_i18n::t!("csv_format.rows_ok", count = output.rows.len()).into_owned(),
                ))
                .child(
                    div()
                        .text_color(if output.skipped.is_empty() {
                            cx.theme().muted_foreground
                        } else {
                            cx.theme().warning
                        })
                        .child(
                            rust_i18n::t!("csv_format.rows_skipped", count = output.skipped.len())
                                .into_owned(),
                        ),
                ),
        );
        body = body.child(parsed_rows_table(cx, &output.rows, PREVIEW_ROWS));
        body.child(skipped_list(cx, &output.skipped))
    }

    fn render_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let form = v_flex()
            .gap_4()
            .child(self.section_identification(cx))
            .child(self.section_csv(cx))
            .child(self.section_columns(cx))
            .child(self.section_dates(cx))
            .child(self.section_amounts(cx))
            .child(self.section_label(cx))
            .child(self.section_filters(cx))
            .child(self.section_transforms(cx))
            .child(self.section_detection(cx));
        let body = v_flex()
            .gap_3()
            .child(self.sample_bar(cx))
            .children(self.raw_table(cx))
            .child(self.analysed(cx));
        let preview = layout::card(cx, Some(tr("csv_format.preview")), body);
        div().child(layout::grid2_weighted(window, form, preview, 2., 3.))
    }
}

/// "ligne 12 : date illisible" for the first skipped rows.
pub fn skipped_list(cx: &App, skipped: &[paraige_core::csv_import::SkippedRow]) -> Div {
    let mut list = v_flex().gap_0p5();
    for row in skipped.iter().take(SKIPPED_ROWS) {
        list = list.child(
            div().text_xs().text_color(cx.theme().warning).child(
                rust_i18n::t!(
                    "csv_format.skipped_line",
                    line = row.line,
                    reason = tr(row.reason.i18n_key())
                )
                .into_owned(),
            ),
        );
    }
    if skipped.len() > SKIPPED_ROWS {
        list = list.child(div().text_xs().child("…"));
    }
    list
}

/// Analysed rows: dates, label, currency, amount, then the value date, balance and operation
/// columns when the file has them.
pub fn parsed_rows_table(
    cx: &App,
    rows: &[paraige_core::csv_import::ParsedRow],
    limit: usize,
) -> Div {
    let shown = &rows[..rows.len().min(limit)];
    let has_value_date = shown.iter().any(|row| row.value_date.is_some());
    let has_balance = shown.iter().any(|row| row.balance.is_some());
    let has_operation = shown.iter().any(|row| row.operation_type.is_some());
    let dash = || SharedString::from("—");
    let text = |value: SharedString| -> AnyElement {
        div().w_full().truncate().child(value).into_any_element()
    };
    let mut headers = vec![text_col(tr("csv_format.col.date"), 80.)];
    if has_value_date {
        headers.push(text_col(tr("csv_format.col.value_date"), 80.));
    }
    headers.push(flex_col(tr("csv_format.col.label")));
    headers.push(text_col(tr("csv_format.col.currency"), 40.));
    headers.push(num_col(tr("csv_format.col.amount"), 90.));
    if has_balance {
        headers.push(num_col(tr("csv_format.col.balance"), 90.));
    }
    if has_operation {
        headers.push(text_col(tr("csv_format.col.operation"), 90.));
    }
    let table_rows: Vec<Vec<AnyElement>> = shown
        .iter()
        .map(|row| {
            let mut cells = vec![text(values::date_text(cx, row.booking_date))];
            if has_value_date {
                cells.push(text(
                    row.value_date
                        .map_or_else(dash, |d| values::date_text(cx, d)),
                ));
            }
            cells.push(text(row.description.clone().into()));
            cells.push(text(row.currency.clone().into()));
            cells.push(values::money(cx, row.amount).into_any_element());
            if has_balance {
                cells.push(match row.balance {
                    Some(balance) => values::money(cx, balance).into_any_element(),
                    None => text(dash()),
                });
            }
            if has_operation {
                cells.push(text(
                    row.operation_type
                        .clone()
                        .map_or_else(dash, SharedString::from),
                ));
            }
            cells
        })
        .collect();
    let mut table = mini_table(cx, &headers, table_rows, None);
    if rows.len() > limit {
        table = table.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    rust_i18n::t!("csv_format.more_rows", count = rows.len() - limit).into_owned(),
                ),
        );
    }
    table
}

impl Render for CsvFormatPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = cx.entity().downgrade();
        let drop_target = page.clone();
        let content = if self.step.is_some() {
            self.render_wizard(window, cx)
        } else {
            self.render_editor(window, cx)
        };
        let title = if self.step.is_some() {
            tr("csv_format.wizard_title").to_string()
        } else {
            self.format.id.clone()
        };
        let cancel = Button::new("cancel-format")
            .label(tr("common.cancel"))
            .ghost()
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.leave(window, cx)));
        let mut actions = h_flex().gap_2();
        if self.step.is_none() {
            actions = actions
                .child(
                    Button::new("view-json")
                        .label(tr("csv_format.view_json"))
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.show_json(window, cx))),
                )
                .child(cancel)
                .child(
                    Button::new("save-format")
                        .label(tr("common.save"))
                        .primary()
                        .small()
                        .disabled(!self.can_save(cx))
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                );
        } else {
            actions = actions.child(cancel);
        }
        // Each wizard step starts at the top of the page.
        let scroll_id =
            gpui_kit::ElementId::NamedInteger("page-content".into(), self.step.unwrap_or(0) as u64);
        let page_view = layout::page_scrolled(cx, title, actions, content, scroll_id);
        // A CSV file dropped anywhere on the page becomes the sample.
        div()
            .id("csv-format-page")
            .size_full()
            .child(page_view)
            .on_drop(move |paths: &ExternalPaths, window, cx| {
                let Some(path) = paths.paths().first() else {
                    return;
                };
                let Some(sample) = super::read_sample_file(path, cx) else {
                    return;
                };
                let _ = drop_target.update(cx, |page, cx| page.load_sample(sample, window, cx));
            })
    }
}
