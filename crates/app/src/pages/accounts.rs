//! Accounts: balances today (table + breakdown) and their daily evolution (RUST/08-comptes.md).

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use paraige_core::analytics::accounts::{self, AccountsFilter, AccountsView};
use paraige_core::chart_data::PeriodRange;
use paraige_core::ids::AccountId;
use paraige_core::model::AccountType;
use paraige_core::ownership::Holder;
use paraige_core::ownership::Share;
use paraige_core::{Date, Money, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::charts::{self, Item, Series};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::values::BadgeKind;
use crate::ui::{feedback, filters, forms, layout, locale, palette};

/// Height of one table row, to size the table to its content.
const ROW_HEIGHT: f32 = 33.;
/// Beyond this many rows, the table scrolls.
const MAX_VISIBLE_ROWS: usize = 14;

pub struct AccountsPage {
    filter: AccountsFilter,
    range: PeriodRange,
    view: AccountsView,
    /// Data and language the cached content was built with.
    key: ViewKey,
    table: Entity<TableState<SimpleTable>>,
    _data: Subscription,
}

impl AccountsPage {
    pub fn new(filter: AccountsFilter, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = compute(&filter, PeriodRange::All, cx);
        let table = build_table(&filter, &view, cx).into_state(window, cx);
        AccountsPage {
            filter,
            range: PeriodRange::All,
            view,
            key: app_state::view_key(cx),
            table,
            _data: cx.observe_global_in::<AppData>(
                window,
                |this: &mut AccountsPage, window, cx| {
                    if app_state::view_key(cx) != this.key {
                        this.refresh(window, cx);
                    }
                    cx.notify();
                },
            ),
        }
    }

    /// Recomputes the view and the table (new snapshot, filter or period change).
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = app_state::data(cx);
        if self
            .filter
            .owner
            .is_some_and(|owner| data.snapshot.holder_name(owner).is_none())
        {
            self.filter.owner = None;
        }
        self.key = app_state::view_key(cx);
        self.view = compute(&self.filter, self.range, cx);
        self.table = build_table(&self.filter, &self.view, cx).into_state(window, cx);
        cx.notify();
    }

    fn set_type(
        &mut self,
        account_type: Option<AccountType>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filter.account_type = account_type;
        self.refresh(window, cx);
    }

    fn set_owner(&mut self, owner: Option<Holder>, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.owner = owner;
        self.refresh(window, cx);
    }

    fn set_range(&mut self, range: PeriodRange, window: &mut Window, cx: &mut Context<Self>) {
        self.range = range;
        self.refresh(window, cx);
    }

    /// Accounts drawn with their own color: all of them up to 8, otherwise the 7 largest (the
    /// others become "Autres"). Color index = position among them sorted by id: an account keeps
    /// its color when the period changes, in both the ring and the evolution chart.
    fn chart_colors(&self) -> HashMap<AccountId, usize> {
        let mut kept: Vec<(AccountId, Money)> = self
            .view
            .rows
            .iter()
            .map(|row| (row.account_id, row.value.abs()))
            .collect();
        if kept.len() > palette::SERIES_COUNT {
            kept.sort_by_key(|(_, value)| std::cmp::Reverse(*value)); // largest first
            kept.truncate(palette::SERIES_COUNT - 1);
        }
        let mut ids: Vec<AccountId> = kept.into_iter().map(|(id, _)| id).collect();
        ids.sort_unstable();
        ids.into_iter()
            .enumerate()
            .map(|(index, id)| (id, index))
            .collect()
    }

    fn render_breakdown(&self, cx: &App) -> Div {
        let colors = self.chart_colors();
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut items = Vec::new();
        let mut others = 0.0;
        for row in self.view.rows.iter().filter(|row| row.value.is_positive()) {
            match colors.get(&row.account_id) {
                Some(&color) => items.push(Item {
                    label: snapshot.account_label(row.account_id).into(),
                    value: row.value.to_f64(),
                    color: palette::series(color, cx),
                }),
                None => others += row.value.to_f64(),
            }
        }
        if others > 0.0 {
            items.push(Item {
                label: tr("common.others"),
                value: others,
                color: palette::others(cx),
            });
        }
        let body = if items.is_empty() {
            no_data(cx)
        } else {
            v_flex()
                .gap_3()
                .child(charts::pie(cx, "accounts-breakdown", items.clone()))
                .child(charts::legend(cx, &items, true))
        };
        layout::card(cx, Some(tr("accounts.breakdown")), body)
    }

    fn render_evolution(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.chart_colors();
        let snapshot = app_state::data(cx).snapshot.clone();
        let days = self
            .view
            .series
            .first()
            .map_or(0, |(_, values)| values.len());
        let chart_dates = dates_from(self.view.chart_start, days);

        let mut series: Vec<Series> = Vec::new();
        let mut others = vec![0.0; days];
        let mut legend = Vec::new();
        // Stable order (by color index), so that areas stack the same way whatever the values.
        let mut ordered: Vec<&(AccountId, Vec<Money>)> = self.view.series.iter().collect();
        ordered.sort_by_key(|(id, _)| colors.get(id).copied().unwrap_or(usize::MAX));
        for (account_id, values) in ordered {
            let values: Vec<f64> = values.iter().map(|value| value.to_f64()).collect();
            match colors.get(account_id) {
                Some(&color) => {
                    let name = series_name(&snapshot, *account_id, self.filter.owner, cx);
                    let color = palette::series(color, cx);
                    legend.push(Item {
                        label: name.clone(),
                        value: *values.last().unwrap_or(&0.0),
                        color,
                    });
                    series.push(Series {
                        name,
                        values,
                        color,
                    });
                }
                None => others
                    .iter_mut()
                    .zip(&values)
                    .for_each(|(total, value)| *total += value),
            }
        }
        if others.iter().any(|value| *value != 0.0) {
            let color = palette::others(cx);
            legend.push(Item {
                label: tr("common.others"),
                value: *others.last().unwrap_or(&0.0),
                color,
            });
            series.push(Series {
                name: tr("common.others"),
                values: others,
                color,
            });
        }

        let period = filters::period_range(
            self.range,
            cx.listener(|this, range: &PeriodRange, window, cx| this.set_range(*range, window, cx)),
        );
        let header = h_flex()
            .justify_between()
            .child(layout::section_title(cx, tr("accounts.evolution")))
            .child(period);
        let body = if series.is_empty() || days == 0 {
            no_data(cx)
        } else {
            v_flex()
                .gap_3()
                .child(charts::stacked_area(
                    cx,
                    "accounts-evolution",
                    &chart_dates,
                    series,
                ))
                .child(charts::legend(cx, &legend, true))
        };
        layout::card(cx, None, v_flex().gap_3().child(header).child(body))
    }

    fn render_table(&self, cx: &App) -> Div {
        let visible_rows = (self.view.rows.len() + 1).min(MAX_VISIBLE_ROWS);
        let height = (visible_rows as f32 + 1.) * ROW_HEIGHT + 8.;
        let mut body = v_flex()
            .gap_2()
            .child(div().h(px(height)).child(DataTable::new(&self.table)));
        if self.view.hidden_zero_count > 0 {
            let text = rust_i18n::t!("accounts.hidden_zero", count = self.view.hidden_zero_count)
                .into_owned();
            body = body.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            );
        }
        layout::card(cx, Some(tr("nav.accounts")), body)
    }
}

impl Render for AccountsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut type_choices = vec![(None, tr("common.all"))];
        type_choices.extend(
            self.view
                .available_types
                .iter()
                .map(|account_type| (Some(*account_type), tr(account_type.i18n_key()))),
        );
        let types = filters::segmented(
            "accounts-type",
            type_choices,
            self.filter.account_type,
            cx.listener(|this, account_type: &Option<AccountType>, window, cx| {
                this.set_type(*account_type, window, cx)
            }),
        );
        let owners = filters::owner_filter(
            cx,
            self.filter.owner,
            cx.listener(|this, owner: &Option<Holder>, window, cx| {
                this.set_owner(*owner, window, cx)
            }),
        );
        let actions = h_flex().gap_6().child(types).child(owners);

        let content: AnyElement = if self.view.rows.is_empty() {
            // Only accounts at 0 for these filters: say so, rather than "no account".
            let text = if self.view.hidden_zero_count > 0 {
                rust_i18n::t!("accounts.hidden_zero", count = self.view.hidden_zero_count)
                    .into_owned()
                    .into()
            } else {
                tr("accounts.empty_text")
            };
            feedback::empty_state(
                cx,
                IconName::Landmark,
                tr("accounts.empty_title"),
                text,
                None,
            )
            .into_any_element()
        } else {
            let table = self.render_table(cx);
            let breakdown = self.render_breakdown(cx);
            let evolution = self.render_evolution(cx);
            v_flex()
                .gap_4()
                .child(layout::grid2_weighted(window, table, breakdown, 3., 2.))
                .child(evolution)
                .into_any_element()
        };
        layout::page(cx, tr("nav.accounts"), actions, content)
    }
}

fn compute(filter: &AccountsFilter, range: PeriodRange, cx: &App) -> AccountsView {
    accounts::accounts_view(&app_state::data(cx).snapshot, filter, range, dates::today())
}

/// Columns: owners (all owners) or share (one owner, when not all 100 %), account, balance
/// date, amount; a total row.
fn build_table(filter: &AccountsFilter, view: &AccountsView, cx: &App) -> SimpleTable {
    let snapshot = app_state::data(cx).snapshot.clone();
    let locale = locale(cx);
    let show_owners = filter.owner.is_none();
    let show_share = !show_owners && view.rows.iter().any(|row| row.share != Share::FULL);

    // Wider amounts when one is followed by its conversion ("7 095,64 $ · 6 677,00 €"): the
    // other columns give up the room.
    let foreign = view
        .rows
        .iter()
        .any(|row| row.currency != snapshot.reference_currency());
    let (owners_width, account_width, as_of_width, amount_width) = if foreign {
        (120., 200., 100., 180.)
    } else {
        (150., 210., 100., 124.)
    };
    let mut columns = Vec::new();
    if show_owners {
        columns.push(ColumnDef::text(
            "owners",
            tr("accounts.owners"),
            owners_width,
        ));
    }
    columns.push(ColumnDef::text(
        "account",
        tr("accounts.account"),
        account_width,
    ));
    if show_share {
        columns.push(ColumnDef::number("share", tr("accounts.share"), 80.));
    }
    columns.push(ColumnDef::text("as_of", tr("accounts.as_of"), as_of_width));
    columns.push(ColumnDef::number(
        "amount",
        tr("common.amount"),
        amount_width,
    ));

    let rows = view
        .rows
        .iter()
        .map(|row| {
            let mut cells = Vec::new();
            if show_owners {
                cells.push(Cell::Muted(
                    forms::owners_label(&snapshot, &row.owners, locale).into(),
                ));
            }
            let label: SharedString = snapshot.account_label(row.account_id).into();
            let holds_assets = snapshot.holds_assets(row.account_id);
            // An account holding assets (RUST/33): "Écart +45 €" when the bank's balance
            // disagrees with its assets, "Actifs" otherwise. Short: the name stays readable.
            let assets_badge = holds_assets.then(|| match row.bank.filter(|bank| bank.differs()) {
                Some(bank) => (
                    rust_i18n::t!(
                        "accounts.bank_gap",
                        gap = format::money_whole(bank.gap(), true, locale)
                    )
                    .into_owned()
                    .into(),
                    BadgeKind::Warning,
                ),
                None => (tr("accounts.holds_assets"), BadgeKind::Info),
            });
            cells.push(match (assets_badge, row.blocked_until) {
                (Some((badge, kind)), _) => Cell::TextBadge {
                    text: label,
                    badge,
                    kind,
                },
                (None, Some(until)) => Cell::TextBadge {
                    text: label,
                    // Short, so that the account name stays readable: the year when far away,
                    // the month and year when close.
                    badge: rust_i18n::t!(
                        "accounts.blocked_short",
                        until = if until.year() > paraige_core::dates::today().year() + 1 {
                            until.year().to_string()
                        } else {
                            format!("{:02}/{}", until.month(), until.year())
                        }
                    )
                    .into_owned()
                    .into(),
                    kind: BadgeKind::Warning,
                },
                (None, None) => Cell::Text(label),
            });
            if show_share {
                let percent = format::decimal(row.share.percent(), 2, locale);
                cells.push(Cell::Muted(format!("{percent} %").into()));
            }
            if holds_assets {
                // Worth its assets at today's prices, whatever the date of the bank's balance.
                cells.push(Cell::DateAge {
                    date: Some(paraige_core::dates::today()),
                    stale: false,
                });
                cells.push(Cell::Money(row.value));
            } else if row.no_balance {
                // A new account: no balance yet, "—" rather than a misleading 0.
                cells.push(Cell::DateAge {
                    date: None,
                    stale: false,
                });
                cells.push(Cell::Muted("—".into()));
            } else {
                cells.push(Cell::DateAge {
                    date: row.as_of,
                    stale: row.stale,
                });
                cells.push(Cell::MoneyConverted {
                    native: row.native,
                    currency: row.currency.clone().into(),
                    value: (!row.rate_missing).then_some(row.value),
                    signed: false,
                });
            }
            cells
        })
        .collect();

    let mut footer = vec![Cell::Text(tr("common.total"))];
    footer.resize(columns.len() - 1, Cell::Empty);
    footer.push(Cell::Money(view.total));
    // A click opens the account's page (Administration), as in Administration › Comptes.
    let ids: Vec<AccountId> = view.rows.iter().map(|row| row.account_id).collect();
    SimpleTable::new(columns, rows)
        .footer(footer)
        .empty_message(tr("accounts.empty_title"))
        .on_row_click(move |index, _, cx| {
            if let Some(&id) = ids.get(index) {
                app_state::navigate_to(Route::AdminAccountDetail { id }, cx);
            }
        })
}

/// "Livret A - Boursobank", plus "(Alex 50 % · Eva 50 %)" without owner filter.
fn series_name(
    s: &paraige_core::snapshot::Snapshot,
    account_id: AccountId,
    owner: Option<Holder>,
    cx: &App,
) -> SharedString {
    let label = s.account_label(account_id);
    match (owner, s.account(account_id)) {
        (None, Some(account)) => format!(
            "{label} ({})",
            forms::owners_label(s, &account.owners, locale(cx))
        )
        .into(),
        _ => label.into(),
    }
}

/// `count` consecutive days from `start`.
fn dates_from(start: Date, count: usize) -> Vec<Date> {
    let mut result = Vec::with_capacity(count);
    let mut day = start;
    for _ in 0..count {
        result.push(day);
        day = day.tomorrow().unwrap_or(day);
    }
    result
}

fn no_data(cx: &App) -> Div {
    v_flex()
        .py_8()
        .items_center()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(tr("common.no_data"))
}
