//! A stay (RUST/23-vacances.md): what it cost, the transactions taken (exclude, remove), the
//! excluded ones (restore), search to add one, spending per category.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use paraige_core::analytics::holidays::{
    HolidayDetail, TxSource, holiday_detail, search_txs_for_holiday,
};
use paraige_core::ids::{HolidayId, TxId};
use paraige_core::model::{Holiday, HolidayLink, LinkMode, Tx};
use paraige_core::snapshot::Snapshot;
use paraige_core::{Money, format};

use super::admin_banks::field;
use super::holidays::{HolidayForm, budget_bar, period_text};
use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::mini_table::{flex_col, mini_table, num_col, text_col};
use crate::ui::values::{self, BadgeKind};
use crate::ui::{feedback, kpi, layout, locale};

pub struct HolidayDetailPage {
    id: HolidayId,
    search: Entity<InputState>,
    show_excluded: bool,
    _subscriptions: Vec<Subscription>,
}

fn write_link(link: HolidayLink, cx: &mut App) {
    app_state::run_write(cx, tr("admin.save_failed"), move |db| {
        db.write(|conn| paraige_store::holidays::upsert_link(conn, &link))
    });
}

fn delete_link(holiday_id: HolidayId, tx_id: TxId, cx: &mut App) {
    app_state::run_write(cx, tr("admin.save_failed"), move |db| {
        db.write(|conn| paraige_store::holidays::delete_link(conn, holiday_id, tx_id).map(|_| ()))
    });
}

/// "Compte courant — Crédit Mutuel".
fn account_text(s: &Snapshot, tx: &Tx) -> String {
    s.account_label(tx.account_id)
}

fn category_text(s: &Snapshot, tx: &Tx) -> SharedString {
    tx.category_id
        .and_then(|id| s.category(id))
        .map(|c| SharedString::from(c.name.clone()))
        .unwrap_or_else(|| tr("category.none"))
}

impl HolidayDetailPage {
    pub fn new(id: HolidayId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("holidays.search_tx_placeholder"))
        });
        HolidayDetailPage {
            id,
            show_excluded: false,
            _subscriptions: vec![
                cx.observe_global::<AppData>(|_, cx| cx.notify()),
                cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
            ],
            search,
        }
    }

    fn render_summary(&self, holiday: &Holiday, detail: &HolidayDetail, cx: &App) -> Div {
        let snapshot = &app_state::data(cx).snapshot;
        let owner = holiday
            .owner_id
            .and_then(|id| snapshot.owner(id))
            .map(|o| o.display_name.clone())
            .unwrap_or_else(|| tr("holidays.all_owners").to_string());
        let mut infos = h_flex()
            .gap_8()
            .text_sm()
            .flex_wrap()
            .child(field(cx, tr("holidays.dates"), period_text(holiday, cx)))
            .child(field(
                cx,
                tr("holidays.duration"),
                rust_i18n::t!("holidays.days", count = detail.duration_days).into_owned(),
            ))
            .child(field(cx, tr("holidays.owner"), owner));
        if let Some(description) = &holiday.description {
            infos = infos.child(field(cx, tr("holidays.description"), description.clone()));
        }
        // Budget tile: the remaining amount below it, coloured.
        let mut tiles = vec![kpi::kpi_tile(cx, tr("holidays.spent"), detail.spent, None)];
        if let Some(budget) = holiday.budget {
            tiles.push(kpi::kpi_tile(
                cx,
                tr("holidays.budget"),
                budget,
                detail.budget_diff,
            ));
        }
        let kpis = kpi::kpi_row(tiles);
        let mut body = v_flex().gap_4().child(infos).child(kpis);
        if let Some(pct) = detail.budget_pct {
            body = body.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(budget_bar(cx, pct, 420.))
                    .child(div().text_sm().child(format!("{pct} %"))),
            );
        }
        body.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr("holidays.auto_help")),
        )
    }

    fn render_effective(&self, holiday: &Holiday, detail: &HolidayDetail, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let holiday_id = holiday.id;
        let rows: Vec<Vec<AnyElement>> = detail
            .effective
            .iter()
            .filter_map(|(tx_id, source)| {
                let tx = snapshot.txs.get(*tx_id)?;
                let tx_id = *tx_id;
                let mut label = h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().truncate().child(tx.description.clone()));
                let action = match source {
                    TxSource::Auto => {
                        Button::new(ElementId::NamedInteger("exclude".into(), tx_id as u64))
                            .label(tr("holidays.exclude"))
                            .ghost()
                            .xsmall()
                            .on_click(move |_, _, cx| {
                                write_link(
                                    HolidayLink {
                                        holiday_id,
                                        tx_id,
                                        mode: LinkMode::Exclude,
                                        note: None,
                                    },
                                    cx,
                                )
                            })
                    }
                    TxSource::Manual => {
                        label = label.child(values::badge(tr("holidays.manual"), BadgeKind::Info));
                        Button::new(ElementId::NamedInteger("remove".into(), tx_id as u64))
                            .label(tr("holidays.remove"))
                            .ghost()
                            .xsmall()
                            .on_click(move |_, _, cx| delete_link(holiday_id, tx_id, cx))
                    }
                };
                Some(vec![
                    div()
                        .child(values::date_text(cx, tx.booking_date))
                        .into_any_element(),
                    label.into_any_element(),
                    div()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(account_text(&snapshot, tx))
                        .into_any_element(),
                    div()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(category_text(&snapshot, tx))
                        .into_any_element(),
                    values::tx_amount(cx, &snapshot, tx).into_any_element(),
                    action.into_any_element(),
                ])
            })
            .collect();
        let total: Money = detail
            .effective
            .iter()
            .filter_map(|(id, _)| snapshot.txs.get(*id))
            .filter_map(|tx| snapshot.tx_amount(tx))
            .sum();
        let title = rust_i18n::t!("holidays.effective", count = rows.len()).into_owned();
        let body: AnyElement = if rows.is_empty() {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("holidays.no_tx"))
                .into_any_element()
        } else {
            mini_table(
                cx,
                &[
                    text_col(tr("csv_format.col.date"), 90.),
                    flex_col(tr("csv_format.col.label")),
                    text_col(tr("accounts.account"), 200.),
                    text_col(tr("transactions.category"), 150.),
                    num_col(tr("common.amount"), 110.),
                    num_col(SharedString::default(), 80.),
                ],
                rows,
                Some(vec![
                    div().into_any_element(),
                    div().child(tr("common.total")).into_any_element(),
                    div().into_any_element(),
                    div().into_any_element(),
                    values::money_colored(cx, total).into_any_element(),
                    div().into_any_element(),
                ]),
            )
            .into_any_element()
        };
        layout::card(cx, Some(title.into()), body)
    }

    fn render_categories(&self, detail: &HolidayDetail, cx: &App) -> Div {
        let snapshot = &app_state::data(cx).snapshot;
        let total: i64 = detail
            .by_category
            .iter()
            .map(|(_, m)| m.cents().abs())
            .sum();
        let locale = locale(cx);
        let rows: Vec<Vec<AnyElement>> = detail
            .by_category
            .iter()
            .map(|(category, amount)| {
                let name = category
                    .and_then(|id| snapshot.category(id))
                    .map(|c| SharedString::from(c.name.clone()))
                    .unwrap_or_else(|| tr("category.none"));
                let share = if total > 0 {
                    amount.cents().abs() as f64 * 100. / total as f64
                } else {
                    0.
                };
                vec![
                    div().truncate().child(name).into_any_element(),
                    values::money_colored(cx, *amount).into_any_element(),
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(format::percent(share, 0, locale))
                        .into_any_element(),
                ]
            })
            .collect();
        let body: AnyElement = if rows.is_empty() {
            div().into_any_element()
        } else {
            mini_table(
                cx,
                &[
                    flex_col(tr("transactions.category")),
                    num_col(tr("common.amount"), 110.),
                    num_col(tr("holidays.share"), 70.),
                ],
                rows,
                None,
            )
            .into_any_element()
        };
        layout::card(cx, Some(tr("holidays.by_category")), body)
    }

    fn render_excluded(
        &self,
        holiday: &Holiday,
        detail: &HolidayDetail,
        cx: &mut Context<Self>,
    ) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let holiday_id = holiday.id;
        let mut list = v_flex().gap_0p5();
        for tx_id in &detail.excluded {
            let Some(tx) = snapshot.txs.get(*tx_id) else {
                continue;
            };
            let tx_id = *tx_id;
            list = list.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().w_24().child(values::date_text(cx, tx.booking_date)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(tx.description.clone()),
                    )
                    .child(values::tx_amount(cx, &snapshot, tx))
                    .child(
                        Button::new(ElementId::NamedInteger("restore".into(), tx_id as u64))
                            .label(tr("holidays.restore"))
                            .ghost()
                            .xsmall()
                            .on_click(move |_, _, cx| delete_link(holiday_id, tx_id, cx)),
                    ),
            );
        }
        let page = cx.entity().downgrade();
        layout::collapsible_card(
            cx,
            "holiday-excluded",
            rust_i18n::t!("holidays.excluded", count = detail.excluded.len()).into_owned(),
            self.show_excluded,
            move |_, cx| {
                let _ = page.update(cx, |this, cx| {
                    this.show_excluded = !this.show_excluded;
                    cx.notify();
                });
            },
            None,
            list,
        )
    }

    fn render_search(&self, holiday: &Holiday, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let query = self.search.read(cx).value().to_string();
        let found = search_txs_for_holiday(&snapshot, holiday, &query);
        let holiday_id = holiday.id;
        let mut list = v_flex().gap_0p5();
        for tx_id in found {
            let Some(tx) = snapshot.txs.get(tx_id) else {
                continue;
            };
            list = list.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .py_0p5()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().w_24().child(values::date_text(cx, tx.booking_date)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(tx.description.clone()),
                    )
                    .child(
                        div()
                            .w_48()
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(account_text(&snapshot, tx)),
                    )
                    .child(
                        div()
                            .w_32()
                            .flex()
                            .justify_end()
                            .child(values::tx_amount(cx, &snapshot, tx)),
                    )
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "add-to-holiday".into(),
                            tx_id as u64,
                        ))
                        .label(tr("holidays.add"))
                        .icon(IconName::Plus)
                        .ghost()
                        .xsmall()
                        .on_click(move |_, _, cx| {
                            write_link(
                                HolidayLink {
                                    holiday_id,
                                    tx_id,
                                    mode: LinkMode::Include,
                                    note: None,
                                },
                                cx,
                            )
                        }),
                    ),
            );
        }
        layout::card(
            cx,
            Some(tr("holidays.search_title")),
            v_flex()
                .gap_2()
                .child(Input::new(&self.search).small())
                .child(list),
        )
    }
}

impl Render for HolidayDetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let Some(holiday) = snapshot.holidays.iter().find(|h| h.id == self.id).cloned() else {
            return layout::page(
                cx,
                tr("nav.holiday_detail"),
                div(),
                feedback::empty_state(cx, IconName::Plane, tr("admin.not_found"), "", None),
            );
        };
        let detail = holiday_detail(&snapshot, &holiday);
        let id = holiday.id;
        let title = holiday.title.clone();
        let actions = h_flex()
            .gap_2()
            .child(
                Button::new("edit-holiday")
                    .label(tr("admin.edit"))
                    .small()
                    .on_click(move |_, window, cx| HolidayForm::open(Some(id), window, cx)),
            )
            .child(
                Button::new("delete-holiday")
                    .label(tr("admin.delete"))
                    .danger()
                    .small()
                    .on_click(move |_, window, cx| {
                        feedback::confirm_dialog(
                            window,
                            cx,
                            tr("holidays.delete_title"),
                            rust_i18n::t!("holidays.delete_message", title = title.clone())
                                .into_owned(),
                            tr("admin.delete"),
                            true,
                            move |_, cx| {
                                app_state::run_write_then(
                                    cx,
                                    tr("admin.delete_failed"),
                                    move |db| {
                                        db.write(|conn| paraige_store::holidays::delete(conn, id))
                                    },
                                    |_, cx| app_state::navigate_to(Route::Holidays, cx),
                                );
                            },
                        );
                    }),
            );
        let summary = layout::card(cx, None, self.render_summary(&holiday, &detail, cx));
        let effective = self.render_effective(&holiday, &detail, cx);
        let categories = self.render_categories(&detail, cx);
        let excluded = self.render_excluded(&holiday, &detail, cx);
        let search = self.render_search(&holiday, cx);
        layout::page(
            cx,
            holiday.title.clone(),
            actions,
            v_flex()
                .gap_4()
                .child(summary)
                .child(effective)
                .child(layout::grid2(window, categories, excluded))
                .child(search),
        )
    }
}
