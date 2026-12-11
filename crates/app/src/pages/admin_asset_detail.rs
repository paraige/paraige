//! Asset page: position (quantity, price, value, invested, gain), chart of the value or the
//! price, trades (add, delete), prices (add, delete). Optionally for one holder (RUST/15).

use std::collections::BTreeSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, div,
    px,
};
use paraige_core::analytics::{assets, performance, valuation};
use paraige_core::assets_admin;
use paraige_core::ids::{AssetId, OwnerId, TradeId};
use paraige_core::model::{Asset, PricePoint, Trade};
use paraige_core::ownership::{Holder, share_of_owner};
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, Decimal, Money, dates, decimal, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::{AssetForm, TradeForm, date_input, delete_button, picked_date};
use crate::price_fetcher;
use crate::ui::forms::{self, ChoiceSelect, owners_label};
use crate::ui::mini_table::{mini_table, num_col, text_col};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::values::{self, BadgeKind};
use crate::ui::{charts, feedback, filters, layout, locale, palette};

/// Height of one table row, to size the price table to its content.
const ROW_HEIGHT: f32 = 33.;

/// What the chart shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChartMode {
    Value,
    Price,
}

pub struct AdminAssetDetailPage {
    asset_id: AssetId,
    owner: Option<OwnerId>,
    chart: ChartMode,
    key: ViewKey,
    price_date: Entity<DatePickerState>,
    price_amount: Entity<InputState>,
    price_currency: ChoiceSelect,
    price_error: Option<SharedString>,
    prices: Entity<TableState<SimpleTable>>,
    /// Date and currency of each price row (most recent first).
    price_keys: Vec<(Date, String)>,
    selection: BTreeSet<usize>,
    _subscriptions: Vec<Subscription>,
}

impl AdminAssetDetailPage {
    pub fn new(
        asset_id: AssetId,
        owner: Option<OwnerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let price_date = date_input(Some(dates::today()), window, cx);
        let example = format::amount_example(locale(cx));
        let price_amount = cx.new(|cx| InputState::new(window, cx).placeholder(example));
        let usual = assets_admin::usual_currency(&app_state::data(cx).snapshot, asset_id);
        let price_currency = forms::currency_select(&usual, window, cx);
        let prices = price_table(cx.entity().downgrade(), window, cx);
        let subscriptions = vec![
            cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    this.prices = price_table(cx.entity().downgrade(), window, cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
            cx.subscribe(&price_date, |_, _, _: &DatePickerEvent, cx| cx.notify()),
            cx.observe(&price_currency, |_, _, cx| cx.notify()),
            cx.subscribe(&price_amount, |this, _, _: &InputEvent, cx| {
                this.price_error = None;
                cx.notify();
            }),
        ];
        let mut page = AdminAssetDetailPage {
            asset_id,
            owner,
            chart: ChartMode::Value,
            key: app_state::view_key(cx),
            price_date,
            price_amount,
            price_currency,
            price_error: None,
            prices,
            price_keys: Vec::new(),
            selection: BTreeSet::new(),
            _subscriptions: subscriptions,
        };
        page.refresh(cx);
        page
    }

    /// Rebuilds the price table from the snapshot.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let mut points: Vec<PricePoint> = snapshot.all_prices_of(self.asset_id);
        points.reverse();
        self.price_keys = points
            .iter()
            .map(|point| (point.date, point.currency.clone()))
            .collect();
        let rows: Vec<Vec<Cell>> = points
            .iter()
            .map(|point| {
                vec![
                    Cell::Date(point.date),
                    Cell::Text(format::price_in(point.price, 4, &point.currency, locale).into()),
                    Cell::Muted(point.source.clone().into()),
                ]
            })
            .collect();
        self.selection.clear();
        self.prices.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows, None);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn save_price(&mut self, cx: &mut Context<Self>) {
        let Some(date) = picked_date(&self.price_date, cx) else {
            self.price_error = Some(tr("admin.error.date_required"));
            cx.notify();
            return;
        };
        let price = match decimal::parse_user_input(&self.price_amount.read(cx).value()) {
            Ok(price) if price > Decimal::ZERO => price,
            Ok(_) => {
                self.price_error = Some(tr("admin.error.positive"));
                cx.notify();
                return;
            }
            Err(error) => {
                self.price_error = Some(tr(error.i18n_key()));
                cx.notify();
                return;
            }
        };
        let point = PricePoint {
            asset_id: self.asset_id,
            date,
            currency: forms::selected_currency(&self.price_currency, cx),
            price,
            source: "manual".to_string(),
        };
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| db.write(|conn| paraige_store::prices::upsert(conn, &point)),
            |_, cx| feedback::notify_success(cx, tr("asset.price_saved")),
        );
    }

    fn delete_prices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<(Date, String)> = self
            .selection
            .iter()
            .filter_map(|&index| self.price_keys.get(index).cloned())
            .collect();
        let asset_id = self.asset_id;
        let message = rust_i18n::t!("asset.prices_delete_message", count = keys.len()).into_owned();
        feedback::confirm_dialog(
            window,
            cx,
            tr("asset.prices_delete_title"),
            message,
            tr("admin.delete"),
            true,
            move |_, cx| {
                let keys = keys.clone();
                app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                    db.write(|conn| {
                        for (date, currency) in &keys {
                            paraige_store::prices::delete(conn, asset_id, *date, currency)?;
                        }
                        Ok(())
                    })
                });
            },
        );
    }

    /// Deletes a trade after confirmation, unless a later sale needs it.
    fn delete_trade(trade_id: TradeId, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        if let Some(key) = assets_admin::validate_trade_deletion(&snapshot, trade_id) {
            feedback::notify_error(cx, tr(key));
            return;
        }
        feedback::confirm_dialog(
            window,
            cx,
            tr("asset.trade_delete_title"),
            tr("admin.delete_message"),
            tr("admin.delete"),
            true,
            move |_, cx| {
                app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                    db.write(|conn| paraige_store::trades::delete(conn, trade_id))
                });
            },
        );
    }

    /// Quantity, last price, value, invested, unrealized gain (of the filtered holder).
    fn render_position(&self, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let today = dates::today();
        let quantity = valuation::quantity_at(
            &snapshot,
            self.owner.map(Holder::Owner),
            self.asset_id,
            today,
        );
        // Latest price in any currency, converted (like the Assets page).
        let quote = valuation::latest_quote_at(&snapshot, self.asset_id, today);
        let price =
            quote.and_then(|quote| snapshot.convert_price(quote.price, &quote.currency, today));
        let value = price.map_or(Money::ZERO, |price| {
            Money::try_from_decimal(quantity * price).unwrap_or(Money::ZERO)
        });
        let (_, invested) = assets::cost_basis(
            &snapshot,
            self.asset_id,
            self.owner.map(Holder::Owner),
            today,
        );
        let gain = value - invested;
        let gain_pct = (!invested.is_zero()).then(|| gain.to_f64() / invested.to_f64() * 100.);
        let asset_id = self.asset_id;
        let performance =
            performance::performance(&snapshot, self.owner.map(Holder::Owner), today, |asset| {
                asset.id == asset_id
            });
        let cell = |label: &str, value: AnyElement| {
            v_flex()
                .gap_0p5()
                .min_w(px(150.))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(label).to_uppercase()),
                )
                .child(value)
        };
        let text = |value: String| div().text_lg().child(value).into_any_element();
        let price_text = match price.zip(quote) {
            Some((price, quote)) => {
                // A price in another currency: as known, then its date ("120 $ · 03/12/2026").
                let mut detail = format::date(quote.date, locale);
                if quote.currency != snapshot.reference_currency() {
                    detail = format!(
                        "{} · {detail}",
                        format::price_in(quote.price, 4, &quote.currency, locale)
                    );
                }
                h_flex()
                    .gap_2()
                    .items_baseline()
                    .child(div().text_lg().child(format::price(price, 4, locale)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    )
                    .into_any_element()
            }
            None => text("—".into()),
        };
        layout::card(
            cx,
            None,
            h_flex()
                .flex_wrap()
                .gap_x_10()
                .gap_y_4()
                .child(cell(
                    "asset.quantity",
                    text(format::decimal(quantity, 6, locale)),
                ))
                .child(cell("asset.last_price", price_text))
                .child(cell(
                    "asset.value",
                    values::money(cx, value).text_lg().into_any_element(),
                ))
                .child(cell(
                    "assets.invested",
                    values::money(cx, invested).text_lg().into_any_element(),
                ))
                .child(cell(
                    "assets.gain",
                    h_flex()
                        .gap_2()
                        .items_baseline()
                        .child(values::money_colored(cx, gain).text_lg())
                        .child(values::percent_colored(cx, gain_pct).text_sm())
                        .into_any_element(),
                ))
                .children(performance.as_ref().map(|performance| {
                    cell(
                        "assets.annual_return",
                        annual_return(cx, performance).into_any_element(),
                    )
                }))
                .children(
                    performance
                        .filter(|performance| !performance.dividends.is_zero())
                        .map(|performance| {
                            cell(
                                "assets.dividends",
                                values::money(cx, performance.dividends)
                                    .text_lg()
                                    .into_any_element(),
                            )
                        }),
                ),
        )
    }

    /// Daily value of the position since its first trade, or the price points.
    fn render_chart(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let today = dates::today();
        let (dates_list, values_list): (Vec<Date>, Vec<f64>) = match self.chart {
            ChartMode::Value => {
                let first = snapshot
                    .trades_of(self.asset_id)
                    .iter()
                    .find(|trade| {
                        self.owner
                            .is_none_or(|owner| share_of_owner(&trade.owners, owner).is_some())
                    })
                    .map(|trade| trade.date);
                match first {
                    Some(start) if start <= today => {
                        let values = assets::position_daily_values(
                            &snapshot,
                            self.owner.map(Holder::Owner),
                            self.asset_id,
                            start,
                            today,
                        );
                        let days = (0..values.len() as i64)
                            .map(|offset| dates::add_days(start, offset))
                            .collect();
                        (days, values)
                    }
                    _ => (Vec::new(), Vec::new()),
                }
            }
            // In the reference currency, at the rate of each price's day.
            ChartMode::Price => snapshot
                .quotes_of(self.asset_id)
                .iter()
                .filter_map(|point| {
                    let price = snapshot.convert_price(point.price, &point.currency, point.date)?;
                    Some((point.date, decimal::to_f64(price)))
                })
                .unzip(),
        };
        let body = if dates_list.len() < 2 {
            div()
                .py_8()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("common.no_data"))
        } else {
            charts::line(
                cx,
                "asset-chart",
                &dates_list,
                &values_list,
                palette::series(0, cx),
            )
        };
        let page = cx.entity().downgrade();
        let switch = filters::segmented(
            "asset-chart-mode",
            vec![
                (ChartMode::Value, tr("asset.value")),
                (ChartMode::Price, tr("asset.price")),
            ],
            self.chart,
            move |mode, _, cx| {
                let mode = *mode;
                let _ = page.update(cx, |this, cx| {
                    this.chart = mode;
                    cx.notify();
                });
            },
        );
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("asset.evolution")))
                        .child(switch),
                )
                .child(body),
        )
    }

    fn render_trades(&self, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let mut trades: Vec<&Trade> = snapshot
            .trades_of(self.asset_id)
            .iter()
            .filter(|trade| {
                self.owner
                    .is_none_or(|owner| share_of_owner(&trade.owners, owner).is_some())
            })
            .collect();
        trades.reverse(); // most recent first
        let rows: Vec<Vec<AnyElement>> = trades
            .iter()
            .map(|trade| {
                let trade_id = trade.id;
                let dividend = trade.side == paraige_core::model::TradeSide::Dividend;
                // A dividend: what was received, net of what was withheld.
                let total = if dividend {
                    trade.cash_flow()
                } else {
                    trade.cost()
                };
                let total = Money::try_from_decimal(total).unwrap_or(Money::ZERO);
                let side = match trade.side {
                    paraige_core::model::TradeSide::Buy => {
                        values::badge(tr(trade.side.i18n_key()), BadgeKind::Success)
                    }
                    paraige_core::model::TradeSide::Sell => {
                        values::badge(tr(trade.side.i18n_key()), BadgeKind::Warning)
                    }
                    paraige_core::model::TradeSide::Dividend => {
                        values::badge(tr(trade.side.i18n_key()), BadgeKind::Info)
                    }
                };
                let dash = || {
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child("—")
                        .into_any_element()
                };
                vec![
                    div()
                        .child(format::date(trade.date, locale))
                        .into_any_element(),
                    div()
                        .w_full()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(owners_label(&snapshot, &trade.owners, locale))
                        .into_any_element(),
                    h_flex().child(side).into_any_element(),
                    if dividend {
                        dash()
                    } else {
                        div()
                            .child(format::decimal(trade.quantity, 6, locale))
                            .into_any_element()
                    },
                    if dividend {
                        dash()
                    } else {
                        div()
                            .child(format::price_in(trade.price, 4, &trade.currency, locale))
                            .into_any_element()
                    },
                    values::money_in(cx, trade.fees, &trade.currency).into_any_element(),
                    values::money_in(cx, total, &trade.currency).into_any_element(),
                    Button::new(ElementId::NamedInteger(
                        "trade-delete".into(),
                        trade_id as u64,
                    ))
                    .icon(IconName::X)
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| Self::delete_trade(trade_id, window, cx))
                    .into_any_element(),
                ]
            })
            .collect();
        let asset_id = self.asset_id;
        let owner = self.owner;
        let add = Button::new("add-trade")
            .label(tr("asset.trade_new"))
            .icon(IconName::Plus)
            .small()
            .on_click(move |_, window, cx| TradeForm::open(asset_id, owner, window, cx));
        let body = if rows.is_empty() {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("asset.no_trades"))
        } else {
            mini_table(
                cx,
                &[
                    text_col(tr("admin.date"), 100.),
                    crate::ui::mini_table::flex_col(tr("admin.owners")),
                    text_col(tr("asset.side"), 80.),
                    num_col(tr("asset.quantity"), 110.),
                    num_col(tr("asset.unit_price"), 120.),
                    num_col(tr("asset.fees"), 90.),
                    num_col(tr("asset.total"), 120.),
                    num_col(SharedString::default(), 30.),
                ],
                rows,
                None,
            )
        };
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("asset.trades")))
                        .child(add),
                )
                .child(body),
        )
    }

    fn render_prices(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut form = v_flex().gap_2().child(
            h_flex()
                .gap_3()
                .items_end()
                .child(div().w(px(170.)).child(forms::form_row(
                    cx,
                    tr("admin.date"),
                    DatePicker::new(&self.price_date).placeholder(tr("transactions.pick_date")),
                    None,
                )))
                .child(div().w(px(170.)).child(forms::form_row(
                    cx,
                    tr("asset.unit_price"),
                    Input::new(&self.price_amount),
                    None,
                )))
                .child(div().w(px(130.)).child(forms::form_row(
                    cx,
                    tr("admin.currency"),
                    Select::new(&self.price_currency),
                    None,
                )))
                .child(
                    Button::new("save-price")
                        .label(tr("common.save"))
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.save_price(cx))),
                ),
        );
        if let Some(error) = &self.price_error {
            form = form.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        let currency = forms::selected_currency(&self.price_currency, cx);
        if let Some(date) = picked_date(&self.price_date, cx)
            && snapshot
                .all_prices_of(self.asset_id)
                .iter()
                .any(|point| point.date == date && point.currency == currency)
        {
            let warning =
                rust_i18n::t!("asset.price_exists", date = format::date(date, locale(cx)))
                    .into_owned();
            form = form.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(warning),
            );
        }
        let rows = self.price_keys.len();
        let height = ((rows.min(10) + 1) as f32 * ROW_HEIGHT + 8.).max(140.);
        let selected = self.selection.len();
        let delete = Button::new("delete-prices")
            .label(rust_i18n::t!("admin.delete_selection", count = selected).into_owned())
            .icon(IconName::X)
            .danger()
            .small()
            .disabled(selected == 0)
            .on_click(cx.listener(|this, _, window, cx| this.delete_prices(window, cx)));
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("asset.prices")))
                        .child(delete),
                )
                .child(form)
                .child(div().h(px(height)).child(DataTable::new(&self.prices))),
        )
    }
}

impl Render for AdminAssetDetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let back = Button::new("back-assets")
            .label(tr("nav.admin_assets"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminAssets, cx));
        let Some(asset) = snapshot.asset(self.asset_id).cloned() else {
            return layout::page(
                cx,
                tr("nav.admin_asset_detail"),
                back,
                feedback::empty_state(cx, IconName::Package, tr("admin.not_found"), "", None),
            );
        };
        let asset_id = self.asset_id;
        let trades = snapshot.trades_of(asset_id).len();
        let reason: Option<SharedString> = (trades > 0).then(|| {
            rust_i18n::t!("asset.in_use", trades = trades)
                .into_owned()
                .into()
        });
        let delete = delete_button(cx, None, reason.is_some(), move |window, cx| {
            feedback::confirm_dialog(
                window,
                cx,
                tr("asset.delete_title"),
                tr("asset.delete_message"),
                tr("admin.delete"),
                true,
                move |_, cx| {
                    app_state::run_write_then(
                        cx,
                        tr("admin.delete_failed"),
                        move |db| db.write(|conn| paraige_store::assets::delete(conn, asset_id)),
                        |_, cx| app_state::navigate_to(Route::AdminAssets, cx),
                    );
                },
            );
        });
        let actions = h_flex()
            .gap_2()
            .items_start()
            .child(back)
            .child(
                Button::new("edit-asset")
                    .label(tr("admin.edit"))
                    .small()
                    .on_click(move |_, window, cx| AssetForm::open(Some(asset_id), window, cx)),
            )
            .child(delete);

        // Holder filter: "Tous" and the owners who ever held the asset.
        let mut choices = vec![(None, tr("common.all"))];
        let holders = assets_admin::holders(&snapshot, asset_id, dates::today());
        let holder_count = holders.len();
        for holder in holders {
            if let Some(owner) = snapshot.owner(holder.owner_id) {
                choices.push((Some(holder.owner_id), owner.display_name.clone().into()));
            }
        }
        let page = cx.entity().downgrade();
        let owner_filter = filters::segmented(
            "asset-owner",
            choices,
            self.owner,
            move |owner: &Option<OwnerId>, _, cx| {
                let owner = *owner;
                let _ = page.update(cx, |this, cx| {
                    this.owner = owner;
                    cx.notify();
                });
            },
        );
        let mut info = h_flex()
            .gap_3()
            .items_center()
            .child(values::badge(
                tr(asset.asset_type.i18n_key()),
                BadgeKind::Info,
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(asset.code.clone()),
            )
            .children(account_info(&asset, &snapshot, cx))
            .child(div().flex_1())
            // A single holder: "Tous" and that holder are the same.
            .children((holder_count > 1).then_some(owner_filter));
        if let Some(reason) = reason {
            info = info.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(reason),
            );
        }
        let source = render_source_status(&asset, &snapshot, cx);
        let position = self.render_position(cx);
        let chart = self.render_chart(cx);
        let trades = self.render_trades(cx);
        let prices = self.render_prices(cx);
        layout::page(
            cx,
            asset.label.clone(),
            actions,
            v_flex()
                .gap_4()
                .child(info)
                .child(source)
                .child(position)
                .child(chart)
                .child(layout::grid2_weighted(window, trades, prices, 3., 2.)),
        )
    }
}

/// "Compte : PEA Thomas - BoursoBank" (a link to the account), or "Rattacher à un compte…" for
/// an asset that can be held in one (RUST/33).
fn account_info(asset: &Asset, snapshot: &Snapshot, cx: &App) -> Option<AnyElement> {
    let muted = cx.theme().muted_foreground;
    match asset
        .account_id
        .filter(|id| snapshot.account(*id).is_some())
    {
        Some(id) => Some(
            h_flex()
                .gap_1()
                .text_sm()
                .child(
                    div()
                        .text_color(muted)
                        .child(format!("· {} :", tr("asset.account"))),
                )
                .child(values::link(
                    "asset-account",
                    snapshot.account_label(id),
                    cx,
                    move |_, _, cx| app_state::navigate_to(Route::AdminAccountDetail { id }, cx),
                ))
                .into_any_element(),
        ),
        None if asset.asset_type.can_be_in_account() => {
            let asset_id = asset.id;
            Some(
                h_flex()
                    .text_sm()
                    .child(values::link(
                        "asset-attach",
                        tr("asset.attach"),
                        cx,
                        move |_, window, cx| AssetForm::open(Some(asset_id), window, cx),
                    ))
                    .into_any_element(),
            )
        }
        None => None,
    }
}

/// "Source : JustETF · à jour le 02/12/2026 08:12 [Mettre à jour le cours]", or the last error.
fn render_source_status(asset: &Asset, snapshot: &Snapshot, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let mut row = h_flex()
        .gap_3()
        .items_center()
        .text_sm()
        .child(div().text_color(muted).child(format!(
            "{} : {}",
            tr("asset.price_source"),
            price_fetcher::source_label(&asset.price_source)
        )));
    if !asset.price_source.is_automatic() {
        return row;
    }
    let status = snapshot.fetch_status(asset.id);
    let locale = locale(cx);
    match status {
        Some(status) if status.last_error.is_some() => {
            let error = status.last_error.clone().unwrap_or_default();
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(cx.theme().danger)
                    .child(format!(
                        "⚠ {} ({}) : {error}",
                        tr("fetch.failed_at"),
                        price_fetcher::local_time(status.last_attempt_at, locale)
                    )),
            );
        }
        Some(status) => {
            if let Some(ok) = status.last_ok_at {
                row = row.child(
                    div().flex_1().text_color(muted).child(
                        rust_i18n::t!(
                            "fetch.updated_at",
                            when = price_fetcher::local_time(ok, locale)
                        )
                        .into_owned(),
                    ),
                );
            }
        }
        None => {
            row = row.child(div().flex_1().text_color(muted).child(tr("fetch.never")));
        }
    }
    let asset_id = asset.id;
    let running = app_state::data(cx).fetch_running;
    row.child(
        Button::new("fetch-asset")
            .label(tr("fetch.update_one"))
            .icon(IconName::RefreshCw)
            .small()
            .loading(running)
            .disabled(running)
            .on_click(move |_, _, cx| price_fetcher::run_now(cx, Some(asset_id))),
    )
}

/// Prices: Date | Cours | Source, multiple selection (deletion).
fn price_table(
    page: WeakEntity<AdminAssetDetailPage>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TableState<SimpleTable>> {
    SimpleTable::new(
        vec![
            ColumnDef::text("date", tr("admin.date"), 110.),
            ColumnDef::number("price", tr("asset.price"), 120.),
            ColumnDef::text("source", tr("admin.source"), 120.),
        ],
        Vec::new(),
    )
    .empty_message(tr("asset.no_prices"))
    .selectable(move |selection, _, cx| {
        let selection = selection.clone();
        let _ = page.update(cx, |this, cx| {
            this.selection = selection;
            cx.notify();
        });
    })
    .into_state(window, cx)
}

/// "+6,8 %" a year and, below, since when; "—" and why when there is no rate.
pub(crate) fn annual_return(cx: &App, performance: &performance::Performance) -> Div {
    let detail = match performance.annual_pct {
        Some(_) => rust_i18n::t!(
            "assets.annual_return_since",
            date = format::date(performance.since, locale(cx))
        )
        .into_owned(),
        None => tr("assets.annual_return_none").to_string(),
    };
    h_flex()
        .gap_2()
        .items_baseline()
        .child(values::percent_colored(cx, performance.annual_pct).text_lg())
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(detail),
        )
}
