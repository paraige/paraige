//! Administration › Objectifs budgétaires: monthly budget per category, spent this month,
//! progress; new, edit, delete (RUST/14). Flux and Récap link here ("Gérer ›").

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, Context, ElementId, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, px, relative,
};
use paraige_core::YearMonth;
use paraige_core::analytics::budgets;
use paraige_core::ids::CategoryId;
use paraige_core::text::search_key;

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::pages::admin_forms::BudgetForm;
use crate::ui::mini_table::{flex_col, mini_table, num_col, text_col};
use crate::ui::{feedback, layout, values};

pub struct AdminBudgetsPage {
    _data: Subscription,
}

impl AdminBudgetsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminBudgetsPage {
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for AdminBudgetsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let month = YearMonth::current();
        let (muted, success, danger) = (cx.theme().muted, cx.theme().success, cx.theme().danger);
        let mut lines: Vec<(CategoryId, String, paraige_core::Money)> = snapshot
            .budgets
            .iter()
            .map(|budget| {
                let name = snapshot
                    .category(budget.category_id)
                    .map(|category| category.name.clone())
                    .unwrap_or_default();
                (budget.category_id, name, budget.monthly)
            })
            .collect();
        lines.sort_by_key(|(_, name, _)| search_key(name));

        let rows: Vec<Vec<AnyElement>> = lines
            .iter()
            .map(|(id, name, monthly)| {
                let id = *id;
                let spent = budgets::category_month_spend(&snapshot, id, month, None);
                let pct = if monthly.is_positive() {
                    spent.cents() * 100 / monthly.cents()
                } else {
                    0
                };
                let bar = h_flex()
                    .w_full()
                    .gap_2()
                    .child(
                        div().flex_1().h_2().rounded_full().bg(muted).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative((pct as f32 / 100.).min(1.)))
                                .bg(if pct > 100 { danger } else { success }),
                        ),
                    )
                    .child(
                        div()
                            .w_12()
                            .text_right()
                            .text_xs()
                            .child(format!("{pct} %")),
                    );
                let name_for_delete = name.clone();
                let actions = h_flex()
                    .gap_1()
                    .child(
                        Button::new(ElementId::NamedInteger("budget-edit".into(), id as u64))
                            .icon(IconName::Pencil)
                            .ghost()
                            .xsmall()
                            .on_click(move |_, window, cx| BudgetForm::open(Some(id), window, cx)),
                    )
                    .child(
                        Button::new(ElementId::NamedInteger("budget-delete".into(), id as u64))
                            .icon(IconName::X)
                            .ghost()
                            .xsmall()
                            .on_click(move |_, window, cx| {
                                let message = rust_i18n::t!(
                                    "admin.budget_delete_message",
                                    category = name_for_delete.clone()
                                )
                                .into_owned();
                                feedback::confirm_dialog(
                                    window,
                                    cx,
                                    tr("admin.budget_delete_title"),
                                    message,
                                    tr("admin.delete"),
                                    true,
                                    move |_, cx| {
                                        app_state::run_write(
                                            cx,
                                            tr("admin.delete_failed"),
                                            move |db| {
                                                db.write(|conn| {
                                                    paraige_store::budgets::delete(conn, id)
                                                })
                                            },
                                        );
                                    },
                                );
                            }),
                    );
                vec![
                    div().truncate().child(name.clone()).into_any_element(),
                    values::money(cx, *monthly).into_any_element(),
                    values::money(cx, spent).into_any_element(),
                    bar.into_any_element(),
                    actions.into_any_element(),
                ]
            })
            .collect();

        let new_budget = Button::new("new-budget")
            .label(tr("admin.budget_new"))
            .icon(IconName::Plus)
            .primary()
            .small()
            .on_click(|_, window, cx| BudgetForm::open(None, window, cx));
        let content = if rows.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Target,
                tr("admin.budgets_empty"),
                tr("admin.budgets_empty_text"),
                None,
            )
        } else {
            layout::card(
                cx,
                None,
                mini_table(
                    cx,
                    &[
                        flex_col(tr("transactions.category")),
                        num_col(tr("admin.budget_monthly"), 130.),
                        num_col(tr("admin.spent_this_month"), 140.),
                        text_col(tr("cashflow.progress"), 240.),
                        num_col(tr("admin.actions"), 70.),
                    ],
                    rows,
                    None,
                ),
            )
        };
        layout::page(
            cx,
            tr("nav.admin_budgets"),
            new_budget,
            div().max_w(px(900.)).child(content),
        )
    }
}
