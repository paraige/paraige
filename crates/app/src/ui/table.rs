//! Generic table for simple listings: typed cells, sort on header click, total row, row click.
//!
//! Built on gpui-component's virtualized `DataTable` (hundreds of thousands of rows are fine),
//! which needs a "delegate" describing columns and cells: `SimpleTable` is that delegate.
//! Richer tables (selection, editable cells) get their own delegate (RUST/10).
//!
//! ```ignore
//! let table = SimpleTable::new(columns, rows).footer(total_row).into_state(window, cx);
//! // in render(): DataTable::new(&self.table)
//! ```

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use paraige_core::{Date, Money, format};

use crate::ui::selection;
use crate::ui::values::{self, BadgeKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// One column: stable key, header title, width, alignment, sortable or not.
#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub key: &'static str,
    pub title: SharedString,
    pub width: Pixels,
    pub align: Align,
    pub sortable: bool,
}

impl ColumnDef {
    /// Left-aligned, sortable column.
    pub fn text(key: &'static str, title: impl Into<SharedString>, width: f32) -> ColumnDef {
        ColumnDef {
            key,
            title: title.into(),
            width: px(width),
            align: Align::Left,
            sortable: true,
        }
    }

    /// Right-aligned, sortable column (amounts, percentages).
    pub fn number(key: &'static str, title: impl Into<SharedString>, width: f32) -> ColumnDef {
        ColumnDef {
            align: Align::Right,
            ..ColumnDef::text(key, title, width)
        }
    }
}

/// Content of a cell. Its type decides how it is drawn and how it is sorted.
#[derive(Debug, Clone)]
pub enum Cell {
    Text(SharedString),
    Muted(SharedString),
    Money(Money),
    MoneyColored(Money),
    MoneyVs {
        value: Money,
        reference: Money,
    },
    /// An amount in another currency than the reference one ("1 234,56 $").
    MoneyIn {
        amount: Money,
        currency: SharedString,
    },
    /// An amount in its own currency and its value in the reference currency (sorted by the
    /// value): "12 400,00 $ · 11 380,00 €"; `value` None without rate.
    MoneyConverted {
        native: Money,
        currency: SharedString,
        value: Option<Money>,
        signed: bool,
    },
    Percent(Option<f64>),
    /// "12 000 € → 15 000 €", the final value colored against the initial one. Sorted by the
    /// final value.
    Evolution {
        first: Money,
        last: Money,
    },
    Date(Date),
    /// A date shown in orange when `stale` (old balance); "—" when missing.
    DateAge {
        date: Option<Date>,
        stale: bool,
    },
    Badge(SharedString, BadgeKind),
    /// Text followed by a small badge ("Livret A" + "Bloqué jusqu'au …").
    TextBadge {
        text: SharedString,
        badge: SharedString,
        kind: BadgeKind,
    },
    Empty,
}

pub type RowClick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// Called with the selected rows (indexes in `rows`) after each change.
pub type OnRowSelection = Rc<dyn Fn(&BTreeSet<usize>, &mut Window, &mut App)>;

pub struct SimpleTable {
    columns: Vec<ColumnDef>,
    rows: Vec<Vec<Cell>>,
    /// "Total" row, drawn in bold after the rows (never sorted).
    footer: Option<Vec<Cell>>,
    /// Called with the index of the clicked row in `rows` (not the displayed position).
    on_row_click: Option<RowClick>,
    empty_message: SharedString,
    /// Displayed order: indexes into `rows`.
    order: Vec<usize>,
    /// Multiple selection (click, cmd-click, shift-click), when enabled.
    on_selection: Option<OnRowSelection>,
    /// Selected rows, as indexes into `rows`.
    selection: BTreeSet<usize>,
    /// Displayed position of the last plain or cmd click (shift-click range start).
    anchor: Option<usize>,
}

impl SimpleTable {
    pub fn new(columns: Vec<ColumnDef>, rows: Vec<Vec<Cell>>) -> SimpleTable {
        let order = (0..rows.len()).collect();
        SimpleTable {
            columns,
            rows,
            footer: None,
            on_row_click: None,
            empty_message: crate::i18n::tr("common.no_data"),
            order,
            on_selection: None,
            selection: BTreeSet::new(),
            anchor: None,
        }
    }

    /// Rows can be selected (click, cmd-click, shift-click); `on_selection` gets the selected
    /// rows (indexes in `rows`). Replaces the row click.
    pub fn selectable(
        mut self,
        on_selection: impl Fn(&BTreeSet<usize>, &mut Window, &mut App) + 'static,
    ) -> SimpleTable {
        self.on_selection = Some(Rc::new(on_selection));
        self
    }

    /// Selects these rows (indexes in `rows`), e.g. "select the duplicates".
    pub fn set_selection(&mut self, selection: BTreeSet<usize>) {
        self.selection = selection;
        self.anchor = None;
    }

    pub fn footer(mut self, footer: Vec<Cell>) -> SimpleTable {
        self.footer = Some(footer);
        self
    }

    pub fn on_row_click(
        mut self,
        on_click: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> SimpleTable {
        self.on_row_click = Some(Rc::new(on_click));
        self
    }

    pub fn empty_message(mut self, message: impl Into<SharedString>) -> SimpleTable {
        self.empty_message = message.into();
        self
    }

    /// Creates the table entity, to keep in the page and draw with `DataTable::new(&entity)`.
    pub fn into_state(self, window: &mut Window, cx: &mut App) -> Entity<TableState<SimpleTable>> {
        cx.new(|cx| TableState::new(self, window, cx).col_movable(false))
    }

    /// Replaces the columns (call `set_rows` next, then refresh the table state).
    pub fn set_columns(&mut self, columns: Vec<ColumnDef>) {
        self.columns = columns;
    }

    /// Replaces the rows (and total), keeping columns and click handler.
    pub fn set_rows(&mut self, rows: Vec<Vec<Cell>>, footer: Option<Vec<Cell>>) {
        self.order = (0..rows.len()).collect();
        self.selection.clear();
        self.anchor = None;
        self.rows = rows;
        self.footer = footer;
    }

    fn cell(&self, row_ix: usize, col_ix: usize) -> &Cell {
        let cells = if row_ix < self.order.len() {
            &self.rows[self.order[row_ix]]
        } else {
            self.footer.as_ref().expect("row index past the footer")
        };
        cells.get(col_ix).unwrap_or(&Cell::Empty)
    }

    fn is_footer(&self, row_ix: usize) -> bool {
        row_ix >= self.order.len()
    }
}

impl TableDelegate for SimpleTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        if self.rows.is_empty() {
            return 0; // no lone "Total" row: the empty state shows instead
        }
        self.order.len() + usize::from(self.footer.is_some())
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let def = &self.columns[col_ix];
        let mut column = Column::new(def.key, def.title.clone()).width(def.width);
        if def.align == Align::Right {
            column = column.text_right();
        }
        if def.sortable {
            column = column.sortable();
        }
        column
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        let rows = &self.rows;
        let mut order: Vec<usize> = (0..rows.len()).collect();
        let empty = Cell::Empty;
        let key = |row: usize| rows[row].get(col_ix).unwrap_or(&empty);
        match sort {
            ColumnSort::Default => {}
            ColumnSort::Ascending => order.sort_by(|&a, &b| compare(key(a), key(b))),
            ColumnSort::Descending => order.sort_by(|&a, &b| compare(key(b), key(a))),
        }
        self.order = order;
        self.anchor = None;
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let row = div().id(("row", row_ix));
        if self.is_footer(row_ix) {
            return row
                .font_weight(FontWeight::SEMIBOLD)
                .border_t_1()
                .border_color(cx.theme().border);
        }
        if self.on_selection.is_some() {
            let original_index = self.order[row_ix];
            let row = if self.selection.contains(&original_index) {
                row.bg(cx.theme().table_active)
            } else {
                row
            };
            let table = cx.entity().downgrade();
            return row.on_click(move |event, window, cx| {
                let modifiers = event.modifiers();
                // Cmd on macOS, Ctrl on Windows and Linux.
                let command = modifiers.secondary(cx);
                let _ = table.update(cx, |state, cx| {
                    let delegate = state.delegate_mut();
                    (delegate.selection, delegate.anchor) = selection::next_selection(
                        &delegate.selection,
                        delegate.anchor,
                        &delegate.order,
                        row_ix,
                        command,
                        modifiers.shift,
                    );
                    if let Some(on_selection) = delegate.on_selection.clone() {
                        on_selection(&delegate.selection, window, cx);
                    }
                    cx.notify();
                });
            });
        }
        match &self.on_row_click {
            Some(on_click) => {
                let on_click = on_click.clone();
                let original_index = self.order[row_ix];
                row.cursor_pointer()
                    .on_click(move |_, window, cx| on_click(original_index, window, cx))
            }
            None => row,
        }
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let align_right = self.columns[col_ix].align == Align::Right;
        let content = render_cell(self.cell(row_ix, col_ix), cx);
        let cell = div()
            .w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(content);
        if align_right { cell.text_right() } else { cell }
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .gap_2()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Inbox).large())
            .child(self.empty_message.clone())
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        match self.cell(row_ix, col_ix) {
            Cell::Text(text) | Cell::Muted(text) | Cell::Badge(text, _) => text.to_string(),
            Cell::Money(money) | Cell::MoneyColored(money) | Cell::MoneyVs { value: money, .. } => {
                money.plain_string()
            }
            Cell::MoneyConverted {
                native, currency, ..
            }
            | Cell::MoneyIn {
                amount: native,
                currency,
            } => format!("{} {currency}", native.plain_string()),
            Cell::Evolution { first, last } => {
                format!("{} -> {}", first.plain_string(), last.plain_string())
            }
            Cell::Percent(Some(value)) => value.to_string(),
            Cell::Date(date)
            | Cell::DateAge {
                date: Some(date), ..
            } => date.to_string(),
            Cell::TextBadge { text, badge, .. } => format!("{text} {badge}"),
            Cell::DateAge { date: None, .. } => String::new(),
            Cell::Percent(None) | Cell::Empty => String::new(),
        }
    }
}

fn render_cell(cell: &Cell, cx: &App) -> gpui_kit::AnyElement {
    match cell {
        Cell::Text(text) => div().child(text.clone()).into_any_element(),
        Cell::Muted(text) => div()
            .text_color(cx.theme().muted_foreground)
            .child(text.clone())
            .into_any_element(),
        Cell::Money(money) => values::money(cx, *money).into_any_element(),
        Cell::MoneyIn { amount, currency } => {
            values::money_in(cx, *amount, currency).into_any_element()
        }
        Cell::MoneyConverted {
            native,
            currency,
            value,
            signed,
        } => values::money_converted(cx, *native, currency, *value, *signed).into_any_element(),
        Cell::MoneyColored(money) => values::money_colored(cx, *money).into_any_element(),
        Cell::MoneyVs { value, reference } => {
            values::money_vs(cx, *value, *reference).into_any_element()
        }
        Cell::Percent(value) => values::percent_colored(cx, *value).into_any_element(),
        Cell::Evolution { first, last } => values::evolution(cx, *first, *last).into_any_element(),
        Cell::Date(date) => div()
            .font_features(values::tabular_numbers())
            .child(format::date(*date, crate::ui::locale(cx)))
            .into_any_element(),
        // In a row, so that the pill keeps its own width instead of filling the cell.
        Cell::DateAge { date, stale } => {
            let color = if *stale {
                cx.theme().warning
            } else {
                cx.theme().foreground
            };
            let text = date.map_or_else(
                || "—".to_string(),
                |date| format::date(date, crate::ui::locale(cx)),
            );
            div()
                .font_features(values::tabular_numbers())
                .text_color(color)
                .child(text)
                .into_any_element()
        }
        Cell::TextBadge { text, badge, kind } => h_flex()
            .gap_2()
            .child(div().min_w_0().truncate().child(text.clone()))
            .child(values::badge(badge.clone(), *kind))
            .into_any_element(),
        Cell::Badge(text, kind) => h_flex()
            .child(values::badge(text.clone(), *kind))
            .into_any_element(),
        Cell::Empty => div().into_any_element(),
    }
}

/// Order of two cells of the same column: by value for amounts and percentages, by date for
/// dates, alphabetically (case and accents ignored) for text. Empty cells come last.
fn compare(a: &Cell, b: &Cell) -> Ordering {
    match (sort_key(a), sort_key(b)) {
        (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(&b),
        (SortKey::Date(a), SortKey::Date(b)) => a.cmp(&b),
        (SortKey::Text(a), SortKey::Text(b)) => a.cmp(&b),
        (a, b) => a.rank().cmp(&b.rank()),
    }
}

enum SortKey {
    Number(f64),
    Date(Date),
    /// Already passed through `search_key`.
    Text(String),
    None,
}

impl SortKey {
    /// Order between different kinds of cells (empty last).
    fn rank(&self) -> u8 {
        match self {
            SortKey::Number(_) => 0,
            SortKey::Date(_) => 1,
            SortKey::Text(_) => 2,
            SortKey::None => 3,
        }
    }
}

fn sort_key(cell: &Cell) -> SortKey {
    match cell {
        Cell::Text(text)
        | Cell::Muted(text)
        | Cell::Badge(text, _)
        | Cell::TextBadge { text, .. } => SortKey::Text(paraige_core::text::search_key(text)),
        Cell::DateAge {
            date: Some(date), ..
        } => SortKey::Date(*date),
        Cell::DateAge { date: None, .. } => SortKey::None,
        Cell::Money(money) | Cell::MoneyColored(money) | Cell::MoneyVs { value: money, .. } => {
            SortKey::Number(money.cents() as f64)
        }
        Cell::MoneyIn { amount, .. } => SortKey::Number(amount.cents() as f64),
        Cell::MoneyConverted { value, native, .. } => {
            SortKey::Number(value.unwrap_or(*native).cents() as f64)
        }
        Cell::Percent(Some(value)) => SortKey::Number(*value),
        Cell::Evolution { last, .. } => SortKey::Number(last.cents() as f64),
        Cell::Date(date) => SortKey::Date(*date),
        Cell::Percent(None) | Cell::Empty => SortKey::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_sort_by_value_then_text_then_empty() {
        let money = |cents| Cell::Money(Money::from_cents(cents));
        let mut cells = [
            Cell::Empty,
            money(500),
            Cell::Text("éclair".into()),
            money(-100),
            Cell::Text("Banane".into()),
            Cell::Percent(None),
        ];
        cells.sort_by(compare);
        let keys: Vec<String> = cells
            .iter()
            .map(|cell| match cell {
                Cell::Money(m) => m.cents().to_string(),
                Cell::Text(t) => t.to_string(),
                _ => "-".to_string(),
            })
            .collect();
        assert_eq!(keys, ["-100", "500", "Banane", "éclair", "-", "-"]);
    }

    #[test]
    fn dates_sort_chronologically() {
        let day = |y, m, d| Cell::Date(Date::new(y, m, d).unwrap());
        assert_eq!(
            compare(&day(2024, 12, 31), &day(2025, 1, 1)),
            Ordering::Less
        );
        assert_eq!(
            compare(&day(2025, 2, 1), &day(2025, 1, 31)),
            Ordering::Greater
        );
    }
}
