//! Administration › Catégories: the categories, their three flags (saved as soon as they are
//! ticked), rules, transactions and budget; new, rename, merge / delete (RUST/14).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, ElementId, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div,
};
use paraige_core::admin;
use paraige_core::analytics::tx_query::{CategoryFilter, TxFilter};
use paraige_core::model::Category;

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::CategoryForm;
use crate::ui::mini_table::{MiniColumn, flex_col, mini_table, num_col};
use crate::ui::{layout, values};

/// One of the flags of a category.
#[derive(Debug, Clone, Copy)]
enum Flag {
    Fixed,
    Income,
    Transfer,
    Savings,
}

impl Flag {
    fn get(self, category: &Category) -> bool {
        match self {
            Flag::Fixed => category.fixed_charge,
            Flag::Income => category.income,
            Flag::Transfer => category.transfer,
            Flag::Savings => category.investment,
        }
    }

    fn set(self, category: &mut Category, value: bool) {
        match self {
            Flag::Fixed => category.fixed_charge = value,
            Flag::Income => category.income = value,
            Flag::Transfer => category.transfer = value,
            Flag::Savings => category.investment = value,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Flag::Fixed => "fixed",
            Flag::Income => "income",
            Flag::Transfer => "transfer",
            Flag::Savings => "savings",
        }
    }
}

pub struct AdminCategoriesPage {
    _data: Subscription,
}

impl AdminCategoriesPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminCategoriesPage {
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

/// Saves a flag right away (no "Enregistrer" button for the boxes).
fn save_flag(mut category: Category, flag: Flag, value: bool, cx: &mut App) {
    flag.set(&mut category, value);
    app_state::run_write(cx, tr("admin.save_failed"), move |db| {
        db.write(|conn| paraige_store::categories::update(conn, &category))
    });
}

fn transactions_of(category: CategoryFilter, cx: &mut App) {
    let filter = TxFilter {
        category,
        ..TxFilter::default()
    };
    app_state::navigate_to(
        Route::Transactions {
            filter: Some(filter),
        },
        cx,
    );
}

/// The number of transactions, as a link to them.
fn count_link(id: ElementId, count: usize, category: CategoryFilter) -> AnyElement {
    Button::new(id)
        .label(count.to_string())
        .link()
        .small()
        .on_click(move |_, _, cx| transactions_of(category, cx))
        .into_any_element()
}

fn centered(element: impl IntoElement) -> AnyElement {
    h_flex()
        .w_full()
        .justify_center()
        .child(element)
        .into_any_element()
}

fn columns() -> Vec<MiniColumn> {
    vec![
        flex_col(tr("admin.category_name")),
        num_col(tr("admin.flag_fixed"), 70.),
        num_col(tr("admin.flag_income"), 70.),
        num_col(tr("admin.flag_transfer"), 80.),
        num_col(tr("admin.flag_savings"), 80.),
        num_col(tr("admin.col_rules"), 70.),
        num_col(tr("admin.col_txs"), 110.),
        num_col(tr("admin.budget_per_month"), 110.),
        num_col(SharedString::default(), 40.),
    ]
}

impl Render for AdminCategoriesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let counts = admin::tx_count_by_category(&snapshot);
        let muted = cx.theme().muted_foreground;
        let dash = || div().text_color(muted).child("–").into_any_element();

        // First line: the uncategorized transactions, with a way to categorize them.
        let uncategorized = counts.get(&None).copied().unwrap_or(0);
        let mut rows: Vec<Vec<AnyElement>> = vec![vec![
            h_flex()
                .gap_3()
                .child(
                    div()
                        .text_color(muted)
                        .child(format!("({})", tr("category.none"))),
                )
                .child(
                    Button::new("categorize")
                        .label(tr("admin.categorize"))
                        .link()
                        .small()
                        .on_click(|_, _, cx| transactions_of(CategoryFilter::Uncategorized, cx)),
                )
                .into_any_element(),
            centered(dash()),
            centered(dash()),
            centered(dash()),
            centered(dash()),
            dash(),
            count_link(
                "uncategorized-count".into(),
                uncategorized,
                CategoryFilter::Uncategorized,
            ),
            dash(),
            div().into_any_element(),
        ]];

        for category in &snapshot.categories {
            let id = category.id;
            let flag_box = |flag: Flag| {
                let category = category.clone();
                centered(
                    Checkbox::new(ElementId::NamedInteger(
                        format!("flag-{}", flag.code()).into(),
                        id as u64,
                    ))
                    .checked(flag.get(&category))
                    .on_click(move |checked: &bool, _, cx| {
                        save_flag(category.clone(), flag, *checked, cx)
                    }),
                )
            };
            let rules = snapshot
                .rules
                .iter()
                .filter(|rule| rule.category_id == id)
                .count();
            let budget = snapshot
                .budgets
                .iter()
                .find(|budget| budget.category_id == id);
            rows.push(vec![
                div()
                    .truncate()
                    .child(category.name.clone())
                    .into_any_element(),
                flag_box(Flag::Fixed),
                flag_box(Flag::Income),
                flag_box(Flag::Transfer),
                flag_box(Flag::Savings),
                div().child(rules.to_string()).into_any_element(),
                count_link(
                    ElementId::NamedInteger("category-count".into(), id as u64),
                    counts.get(&Some(id)).copied().unwrap_or(0),
                    CategoryFilter::Is(id),
                ),
                match budget {
                    Some(budget) => values::money(cx, budget.monthly).into_any_element(),
                    None => dash(),
                },
                Button::new(ElementId::NamedInteger("category-edit".into(), id as u64))
                    .icon(IconName::Ellipsis)
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| CategoryForm::open(Some(id), window, cx))
                    .into_any_element(),
            ]);
        }

        let legend = v_flex()
            .gap_0p5()
            .text_xs()
            .text_color(muted)
            .child(tr("admin.flag_fixed_help"))
            .child(tr("admin.flag_income_help"))
            .child(tr("admin.flag_transfer_help"))
            .child(tr("admin.flag_savings_help"));
        let new_category = Button::new("new-category")
            .label(tr("admin.category_new"))
            .icon(IconName::Plus)
            .primary()
            .small()
            .on_click(|_, window, cx| CategoryForm::open(None, window, cx));
        layout::page(
            cx,
            tr("nav.admin_categories"),
            new_category,
            div().max_w(gpui_kit::px(1000.)).child(layout::card(
                cx,
                None,
                v_flex()
                    .gap_3()
                    .child(legend)
                    .child(mini_table(cx, &columns(), rows, None)),
            )),
        )
    }
}
