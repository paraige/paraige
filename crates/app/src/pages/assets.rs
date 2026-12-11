//! Assets: value of the holdings today by type or by asset, invested amount and unrealized gain,
//! daily evolution (RUST/09-actifs.md).

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use paraige_core::analytics::assets::{self, AssetsFilter, AssetsView, HoldingKey, HoldingRow};
use paraige_core::chart_data::PeriodRange;
use paraige_core::model::AssetType;
use paraige_core::ownership::Holder;
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::ui::charts::{self, Item, Series};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::{feedback, filters, layout, locale, palette};

/// A price older than this (for a quoted asset) is shown in orange.
const STALE_PRICE_DAYS: i64 = 7;
const ROW_HEIGHT: f32 = 33.;
const MAX_VISIBLE_ROWS: usize = 14;

pub struct AssetsPage {
    filter: AssetsFilter,
    range: PeriodRange,
    view: AssetsView,
    /// Data and language the cached content was built with.
    key: ViewKey,
    table: Entity<TableState<SimpleTable>>,
    _data: Subscription,
}

impl AssetsPage {
    pub fn new(filter: AssetsFilter, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = compute(&filter, PeriodRange::All, cx);
        let table = build_table(&filter, &view, cx, window);
        AssetsPage {
            filter,
            range: PeriodRange::All,
            view,
            key: app_state::view_key(cx),
            table,
            _data: cx.observe_global_in::<AppData>(window, |this: &mut AssetsPage, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.refresh(window, cx);
                }
                cx.notify();
            }),
        }
    }

    /// Recomputes the view and the table (new data, language, filter or period).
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
        self.table = build_table(&self.filter, &self.view, cx, window);
        cx.notify();
    }

    fn set_type(
        &mut self,
        asset_type: Option<AssetType>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.filter.asset_type = asset_type;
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

    /// Color of each type or asset, shared by the ring and the evolution chart. Up to 8 keep
    /// their own color, otherwise the 7 largest (others: "Autres"). Index = position in the
    /// stable order (type order, asset id), so it does not change with the period.
    fn colors(&self) -> HashMap<HoldingKey, usize> {
        let value_of = |key: &HoldingKey| {
            self.view
                .rows
                .iter()
                .find(|row| row.key == *key)
                .map_or(0, |row| row.value.cents().abs())
        };
        let mut keys: Vec<HoldingKey> = self.view.series.iter().map(|(key, _)| *key).collect();
        for row in &self.view.rows {
            if !keys.contains(&row.key) {
                keys.push(row.key);
            }
        }
        if keys.len() > palette::SERIES_COUNT {
            keys.sort_by_key(|key| std::cmp::Reverse(value_of(key)));
            keys.truncate(palette::SERIES_COUNT - 1);
        }
        keys.sort_by_key(stable_order);
        keys.into_iter()
            .enumerate()
            .map(|(index, key)| (key, index))
            .collect()
    }

    fn render_table(&self, cx: &App) -> Div {
        let visible_rows = (self.view.rows.len() + 1).min(MAX_VISIBLE_ROWS);
        let height = (visible_rows as f32 + 1.) * ROW_HEIGHT + 8.;
        layout::card(
            cx,
            Some(tr("nav.assets")),
            div().h(px(height)).child(DataTable::new(&self.table)),
        )
    }

    fn render_breakdown(&self, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let colors = self.colors();
        let mut items = Vec::new();
        let mut others = 0.0;
        for row in self.view.rows.iter().filter(|row| row.value.is_positive()) {
            match colors.get(&row.key) {
                Some(&color) => items.push(Item {
                    label: key_label(&snapshot, row.key),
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
                .child(charts::pie(cx, "assets-breakdown", items.clone()))
                .child(charts::legend(cx, &items, true))
        };
        layout::card(cx, Some(tr("accounts.breakdown")), body)
    }

    fn render_evolution(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let colors = self.colors();
        let days = self
            .view
            .series
            .first()
            .map_or(0, |(_, values)| values.len());
        let chart_dates = dates_from(self.view.chart_start, days);

        let mut ordered: Vec<&(HoldingKey, Vec<f64>)> = self.view.series.iter().collect();
        ordered.sort_by_key(|(key, _)| colors.get(key).copied().unwrap_or(usize::MAX));
        let mut series = Vec::new();
        let mut legend = Vec::new();
        let mut others = vec![0.0; days];
        for (key, values) in ordered {
            match colors.get(key) {
                Some(&color) => {
                    let name = key_label(&snapshot, *key);
                    let color = palette::series(color, cx);
                    legend.push(Item {
                        label: name.clone(),
                        value: *values.last().unwrap_or(&0.0),
                        color,
                    });
                    series.push(Series {
                        name,
                        values: values.clone(),
                        color,
                    });
                }
                None => others
                    .iter_mut()
                    .zip(values)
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
                    "assets-evolution",
                    &chart_dates,
                    series,
                ))
                .child(charts::legend(cx, &legend, true))
        };
        layout::card(cx, None, v_flex().gap_3().child(header).child(body))
    }
}

impl Render for AssetsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut type_choices = vec![(None, tr("common.all"))];
        type_choices.extend(
            self.view
                .available_types
                .iter()
                .map(|asset_type| (Some(*asset_type), tr(asset_type.i18n_key()))),
        );
        let types = filters::segmented(
            "assets-type",
            type_choices,
            self.filter.asset_type,
            cx.listener(|this, asset_type: &Option<AssetType>, window, cx| {
                this.set_type(*asset_type, window, cx)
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

        let content: AnyElement = if self.view.rows.is_empty() && self.view.series.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Gem,
                tr("assets.empty_title"),
                tr("assets.empty_text"),
                None,
            )
            .into_any_element()
        } else {
            let table = self.render_table(cx);
            let breakdown = self.render_breakdown(cx);
            let evolution = self.render_evolution(cx);
            // Like the Accounts page: table and breakdown side by side, evolution below.
            v_flex()
                .gap_4()
                .child(layout::grid2_weighted(window, table, breakdown, 3., 2.))
                .child(evolution)
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("assets.tax_note")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("assets.annual_return_help")),
                )
                .into_any_element()
        };
        layout::page(cx, tr("nav.assets"), actions, content)
    }
}

fn compute(filter: &AssetsFilter, range: PeriodRange, cx: &App) -> AssetsView {
    assets::assets_view(&app_state::data(cx).snapshot, filter, range, dates::today())
}

/// "Tous": type, value, gain, %, annual return, invested (dividends); one row opens that type.
/// One type: asset, the same, then quantity, price and its date, holders.
fn build_table(
    filter: &AssetsFilter,
    view: &AssetsView,
    cx: &mut Context<AssetsPage>,
    window: &mut Window,
) -> Entity<TableState<SimpleTable>> {
    let snapshot = app_state::data(cx).snapshot.clone();
    let locale = locale(cx);
    let by_asset = filter.asset_type.is_some();
    let show_holders = by_asset && filter.owner.is_none();
    let stale_before = dates::add_days(dates::today(), -STALE_PRICE_DAYS);

    // Most important first (value, gain), details after: on a narrow card the table scrolls
    // horizontally and the first columns stay visible.
    let mut columns = vec![
        if by_asset {
            ColumnDef::text("asset", tr("assets.asset"), 160.)
        } else {
            ColumnDef::text("type", tr("assets.type"), 108.)
        },
        ColumnDef::number("value", tr("assets.value"), 114.),
        ColumnDef::number("gain", tr("assets.gain"), 124.),
        ColumnDef::number("gain_pct", "%", 84.),
        ColumnDef::number("annual", tr("assets.annual_return_short"), 88.),
        ColumnDef::number("invested", tr("assets.invested"), 114.),
    ];
    // Only for those who receive some (most ETFs reinvest them).
    let show_dividends = !view.total_dividends.is_zero();
    if show_dividends {
        columns.push(ColumnDef::number("dividends", tr("assets.dividends"), 110.));
    }
    if by_asset {
        columns.push(ColumnDef::number("quantity", tr("assets.quantity"), 96.));
        columns.push(ColumnDef::number("price", tr("assets.price"), 110.));
        columns.push(ColumnDef::text("price_date", tr("accounts.as_of"), 96.));
        if show_holders {
            columns.push(ColumnDef::text("holders", tr("accounts.owners"), 140.));
        }
    }

    let rows: Vec<Vec<Cell>> = view
        .rows
        .iter()
        .map(|row| {
            let mut cells = vec![
                Cell::Text(key_label(&snapshot, row.key)),
                Cell::Money(row.value),
                Cell::MoneyColored(row.gain),
                Cell::Percent(row.gain_pct),
                Cell::Percent(row.annual_pct),
                Cell::Money(row.invested),
            ];
            if show_dividends {
                cells.push(Cell::Money(row.dividends));
            }
            if by_asset {
                cells.push(Cell::Text(
                    row.quantity
                        .map(|quantity| format::decimal(quantity, 8, locale))
                        .unwrap_or_default()
                        .into(),
                ));
                // A price in another currency: as known ("120 $"), the value is converted.
                cells.push(Cell::Text(
                    match (&row.native_price, row.price) {
                        (Some((price, currency)), _) => {
                            format::price_in(*price, 4, currency, locale)
                        }
                        (None, Some(price)) => format::price(price, 4, locale),
                        (None, None) => "—".to_string(),
                    }
                    .into(),
                ));
                let fetchable = match row.key {
                    HoldingKey::Asset(asset_id) => snapshot
                        .asset(asset_id)
                        .is_some_and(|asset| asset.price_source.is_automatic()),
                    HoldingKey::Type(_) => false,
                };
                let stale = fetchable && row.price_date.is_none_or(|date| date < stale_before);
                cells.push(Cell::DateAge {
                    date: row.price_date,
                    stale,
                });
                if show_holders {
                    cells.push(Cell::Muted(holders_label(&snapshot, row).into()));
                }
            }
            cells
        })
        .collect();

    let total_gain = view.total - view.total_invested;
    let total_pct = (!view.total_invested.is_zero())
        .then(|| total_gain.to_f64() / view.total_invested.to_f64() * 100.0);
    let mut footer = vec![
        Cell::Text(tr("common.total")),
        Cell::Money(view.total),
        Cell::MoneyColored(total_gain),
        Cell::Percent(total_pct),
        Cell::Percent(view.total_annual_pct),
        Cell::Money(view.total_invested),
    ];
    if show_dividends {
        footer.push(Cell::Money(view.total_dividends));
    }
    footer.resize(columns.len(), Cell::Empty);

    let mut table = SimpleTable::new(columns, rows)
        .footer(footer)
        .empty_message(tr("assets.empty_title"));
    if !by_asset {
        // A type row opens that type.
        let types: Vec<AssetType> = view
            .rows
            .iter()
            .filter_map(|row| match row.key {
                HoldingKey::Type(asset_type) => Some(asset_type),
                HoldingKey::Asset(_) => None,
            })
            .collect();
        let page = cx.entity().downgrade();
        table = table.on_row_click(move |index, window, cx| {
            if let Some(&asset_type) = types.get(index) {
                let _ = page.update(cx, |page, cx| page.set_type(Some(asset_type), window, cx));
            }
        });
    }
    table.into_state(window, cx)
}

fn key_label(s: &Snapshot, key: HoldingKey) -> SharedString {
    match key {
        HoldingKey::Type(asset_type) => tr(asset_type.i18n_key()),
        HoldingKey::Asset(asset_id) => s.asset(asset_id).map_or_else(
            || format!("#{asset_id}").into(),
            |asset| asset.label.clone().into(),
        ),
    }
}

/// "Alex, Eva".
fn holders_label(s: &Snapshot, row: &HoldingRow) -> String {
    row.holders
        .iter()
        .filter_map(|owner_id| s.owner(*owner_id).map(|owner| owner.display_name.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Stable display order: types in enum order, then assets by id.
fn stable_order(key: &HoldingKey) -> (usize, i64) {
    match key {
        HoldingKey::Type(asset_type) => (
            AssetType::ALL
                .iter()
                .position(|candidate| candidate == asset_type)
                .unwrap_or(0),
            0,
        ),
        HoldingKey::Asset(asset_id) => (usize::MAX, *asset_id),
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
