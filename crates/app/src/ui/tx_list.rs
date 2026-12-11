//! Transactions table, reused by Transactions, Cash flow, Holidays, Fixed charges and
//! Categorization (RUST/10-mouvements.md).
//!
//! Virtualized (fine with 1M rows). Selection: click selects one row, cmd-click adds or removes
//! a row, shift-click selects a range. Double-click opens the row (`on_activate`).
//!
//! ```ignore
//! let list = TxList::new(TxListOptions::default()).into_state(window, cx);
//! list.update(cx, |state, cx| { state.delegate_mut().set_rows(snapshot, ids, owner); state.refresh(cx); });
//! // render: DataTable::new(&list)
//! ```

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div,
};
use paraige_core::analytics::tx_query::{self, TxSort, TxSortKey};
use paraige_core::ids::TxId;
use paraige_core::ownership::Holder;
use paraige_core::ownership::Share;
use paraige_core::snapshot::Snapshot;
use paraige_core::{Money, format};

use crate::i18n::tr;
use crate::ui::{forms, locale, selection, values};

/// Which columns and behaviours a list has.
#[derive(Debug, Clone, Copy)]
pub struct TxListOptions {
    pub show_account: bool,
    /// Owners of the account (hidden when an owner filter is active: a share column shows).
    pub show_owners: bool,
    /// Multiple selection (for actions on several rows).
    pub selectable: bool,
    pub show_total_footer: bool,
}

impl Default for TxListOptions {
    fn default() -> Self {
        TxListOptions {
            show_account: true,
            show_owners: true,
            selectable: true,
            show_total_footer: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TxColumn {
    Date,
    Description,
    Account,
    Owners,
    Share,
    Category,
    Amount,
}

pub type OnSelection = Rc<dyn Fn(&BTreeSet<TxId>, &mut Window, &mut App)>;
pub type OnActivate = Rc<dyn Fn(TxId, &mut Window, &mut App)>;

pub struct TxList {
    options: TxListOptions,
    snapshot: Arc<Snapshot>,
    ids: Vec<TxId>,
    /// Filtered owner: amounts stay full, a share column shows, the total uses the shares.
    owner: Option<Holder>,
    columns: Vec<TxColumn>,
    selection: BTreeSet<TxId>,
    /// Row of the last plain or cmd click: start of a shift-click range.
    anchor: Option<usize>,
    on_selection: Option<OnSelection>,
    on_activate: Option<OnActivate>,
    empty_message: SharedString,
}

impl TxList {
    /// An account in another currency than the reference one: amounts may come with their
    /// conversion.
    fn has_foreign_accounts(&self) -> bool {
        let reference = self.snapshot.reference_currency();
        self.snapshot
            .accounts
            .iter()
            .any(|account| account.currency != reference)
    }

    pub fn new(options: TxListOptions) -> TxList {
        let mut list = TxList {
            options,
            snapshot: Arc::new(Snapshot::empty()),
            ids: Vec::new(),
            owner: None,
            columns: Vec::new(),
            selection: BTreeSet::new(),
            anchor: None,
            on_selection: None,
            on_activate: None,
            empty_message: tr("transactions.empty"),
        };
        list.columns = list.compute_columns();
        list
    }

    pub fn on_selection(
        mut self,
        callback: impl Fn(&BTreeSet<TxId>, &mut Window, &mut App) + 'static,
    ) -> TxList {
        self.on_selection = Some(Rc::new(callback));
        self
    }

    pub fn on_activate(
        mut self,
        callback: impl Fn(TxId, &mut Window, &mut App) + 'static,
    ) -> TxList {
        self.on_activate = Some(Rc::new(callback));
        self
    }

    /// Creates the table entity; draw it with `DataTable::new(&entity)`.
    pub fn into_state(self, window: &mut Window, cx: &mut App) -> Entity<TableState<TxList>> {
        cx.new(|cx| TableState::new(self, window, cx).col_movable(false))
    }

    /// Shows `ids` (already sorted). The selection keeps the rows still listed. Call
    /// `TableState::refresh` afterwards (the columns may change with `owner`).
    pub fn set_rows(&mut self, snapshot: Arc<Snapshot>, ids: Vec<TxId>, owner: Option<Holder>) {
        let listed: BTreeSet<TxId> = ids.iter().copied().collect();
        self.selection.retain(|id| listed.contains(id));
        self.anchor = None;
        self.snapshot = snapshot;
        self.ids = ids;
        self.owner = owner;
        self.columns = self.compute_columns();
    }

    /// Number of transactions listed.
    pub fn tx_count(&self) -> usize {
        self.ids.len()
    }

    pub fn selection(&self) -> &BTreeSet<TxId> {
        &self.selection
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.anchor = None;
    }

    fn compute_columns(&self) -> Vec<TxColumn> {
        let mut columns = vec![TxColumn::Date, TxColumn::Description];
        if self.options.show_account {
            columns.push(TxColumn::Account);
        }
        match self.owner {
            None if self.options.show_owners => columns.push(TxColumn::Owners),
            Some(_) => columns.push(TxColumn::Share),
            None => {}
        }
        columns.push(TxColumn::Category);
        columns.push(TxColumn::Amount);
        columns
    }

    fn share_of(&self, tx_account: i64) -> Share {
        self.snapshot
            .account_share(tx_account, self.owner)
            .unwrap_or(Share::FULL)
    }

    /// Click on row `row`: selection rules, then callbacks.
    fn click(
        &mut self,
        row: usize,
        command: bool,
        shift: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(&id) = self.ids.get(row) else {
            return;
        };
        if click_count >= 2 {
            if let Some(on_activate) = self.on_activate.clone() {
                on_activate(id, window, cx);
            }
            return;
        }
        if !self.options.selectable {
            return;
        }
        (self.selection, self.anchor) =
            selection::next_selection(&self.selection, self.anchor, &self.ids, row, command, shift);
        if let Some(on_selection) = self.on_selection.clone() {
            on_selection(&self.selection, window, cx);
        }
    }

    fn is_footer(&self, row: usize) -> bool {
        row >= self.ids.len()
    }

    fn render_footer_cell(&self, column: TxColumn, cx: &App) -> Div {
        match column {
            TxColumn::Description => {
                let text = rust_i18n::t!(
                    "transactions.count",
                    count = format_count(self.ids.len(), cx)
                )
                .into_owned();
                div().child(text)
            }
            TxColumn::Amount => {
                let total: Money = self
                    .ids
                    .iter()
                    .filter_map(|id| self.snapshot.txs.get(*id))
                    // In the reference currency (left out without exchange rate).
                    .filter_map(|tx| {
                        let amount = self.snapshot.tx_amount(tx)?;
                        Some(self.share_of(tx.account_id).apply(amount))
                    })
                    .sum();
                values::money_colored(cx, total)
            }
            _ => div(),
        }
    }
}

fn format_count(count: usize, cx: &App) -> String {
    format::decimal(paraige_core::Decimal::from(count), 0, locale(cx))
}

impl TableDelegate for TxList {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        if self.ids.is_empty() {
            return 0;
        }
        self.ids.len() + usize::from(self.options.show_total_footer)
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let (key, title, width): (&'static str, SharedString, f32) = match self.columns[col_ix] {
            TxColumn::Date => ("date", tr("transactions.date"), 100.),
            // Gives room to the amounts' conversion.
            TxColumn::Description if self.has_foreign_accounts() => {
                ("description", tr("transactions.description"), 280.)
            }
            TxColumn::Description => ("description", tr("transactions.description"), 340.),
            TxColumn::Account => ("account", tr("accounts.account"), 200.),
            TxColumn::Owners => ("owners", tr("accounts.owners"), 150.),
            TxColumn::Share => ("share", tr("accounts.share"), 90.),
            TxColumn::Category => ("category", tr("transactions.category"), 170.),
            // Room for the conversion of amounts in another currency.
            TxColumn::Amount if self.has_foreign_accounts() => {
                ("amount", tr("common.amount"), 190.)
            }
            TxColumn::Amount => ("amount", tr("common.amount"), 130.),
        };
        let column = Column::new(key, title).width(gpui_kit::px(width));
        let column = match self.columns[col_ix] {
            TxColumn::Owners | TxColumn::Share => column,
            _ => column.sortable(),
        };
        if matches!(self.columns[col_ix], TxColumn::Amount | TxColumn::Share) {
            column.text_right()
        } else {
            column
        }
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        let key = match self.columns[col_ix] {
            TxColumn::Date => TxSortKey::Date,
            TxColumn::Description => TxSortKey::Description,
            TxColumn::Account => TxSortKey::Account,
            TxColumn::Category => TxSortKey::Category,
            TxColumn::Amount => TxSortKey::Amount,
            TxColumn::Owners | TxColumn::Share => return,
        };
        let sort = match sort {
            ColumnSort::Default => TxSort::default(),
            ColumnSort::Ascending => TxSort {
                key,
                descending: false,
            },
            ColumnSort::Descending => TxSort {
                key,
                descending: true,
            },
        };
        tx_query::sort_ids(&self.snapshot, &mut self.ids, sort);
        self.anchor = None;
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let row = div().id(("tx-row", row_ix));
        if self.is_footer(row_ix) {
            return row
                .font_weight(FontWeight::SEMIBOLD)
                .border_t_1()
                .border_color(cx.theme().border);
        }
        let selected = self
            .ids
            .get(row_ix)
            .is_some_and(|id| self.selection.contains(id));
        let table = cx.entity().downgrade();
        let row = row.on_click(move |event, window, cx| {
            let modifiers = event.modifiers();
            let click_count = event.click_count();
            // Cmd on macOS, Ctrl on Windows and Linux.
            let command = modifiers.secondary(cx);
            let _ = table.update(cx, |state, cx| {
                state.delegate_mut().click(
                    row_ix,
                    command,
                    modifiers.shift,
                    click_count,
                    window,
                    cx,
                );
                cx.notify();
            });
        });
        if selected {
            row.bg(cx.theme().table_active)
        } else {
            row
        }
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let column = self.columns[col_ix];
        let cell = div()
            .w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis();
        if self.is_footer(row_ix) {
            return cell.child(self.render_footer_cell(column, cx));
        }
        let Some(tx) = self
            .ids
            .get(row_ix)
            .and_then(|id| self.snapshot.txs.get(*id))
        else {
            return cell;
        };
        let s = &self.snapshot;
        match column {
            TxColumn::Date => cell
                .font_features(values::tabular_numbers())
                .child(format::date(tx.booking_date, locale(cx))),
            TxColumn::Description => cell.child(tx.description.clone()),
            TxColumn::Account => cell
                .text_color(cx.theme().muted_foreground)
                .child(s.account_label(tx.account_id)),
            TxColumn::Owners => {
                let owners = s
                    .account(tx.account_id)
                    .map(|account| account.owners.clone())
                    .unwrap_or_default();
                cell.text_color(cx.theme().muted_foreground)
                    .child(forms::owners_label(s, &owners, locale(cx)))
            }
            TxColumn::Share => {
                let share = self.share_of(tx.account_id);
                cell.text_right()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} %",
                        format::decimal(share.percent(), 2, locale(cx))
                    ))
            }
            TxColumn::Category => match tx.category_id.and_then(|id| s.category(id)) {
                Some(category) => cell.child(category.name.clone()),
                None => cell
                    .italic()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("category.none")),
            },
            TxColumn::Amount => cell.child(values::tx_amount(cx, s, tx)),
        }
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
        let Some(tx) = self
            .ids
            .get(row_ix)
            .and_then(|id| self.snapshot.txs.get(*id))
        else {
            return String::new();
        };
        match self.columns[col_ix] {
            TxColumn::Date => tx.booking_date.to_string(),
            TxColumn::Description => tx.description.clone(),
            TxColumn::Amount => tx.amount.plain_string(),
            _ => String::new(),
        }
    }
}
