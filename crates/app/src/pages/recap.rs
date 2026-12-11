//! Recap of a year or of the whole period: net worth at both ends, inflows and outflows,
//! evolution by kind and by type, budgets month by month (RUST/12-recap.md).

use std::collections::BTreeSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, relative,
};
use paraige_core::analytics::budgets::BudgetYearSummary;
use paraige_core::analytics::recap::{self, GroupEvolution, Recap, RecapFilter, RecapPeriod};
use paraige_core::analytics::valuation::NetWorth;
use paraige_core::ids::CategoryId;
use paraige_core::ownership::Holder;
use paraige_core::{Date, Money, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::mini_table::{MiniColumn, flex_col, mini_table, mini_table_highlight, num_col};
use crate::ui::{feedback, filters, kpi, layout, locale, values};

pub struct RecapPage {
    filter: RecapFilter,
    years: Vec<i16>,
    recap: Option<Recap>,
    /// Data and language the cached content was built with.
    key: ViewKey,
    /// Budgets whose monthly table is unfolded.
    expanded: BTreeSet<CategoryId>,
    /// The budgets card (foldable, starts as the setting says).
    budgets_open: bool,
    _data: Subscription,
}

impl RecapPage {
    pub fn new(filter: RecapFilter, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = RecapPage {
            filter,
            years: Vec::new(),
            recap: None,
            key: app_state::view_key(cx),
            expanded: BTreeSet::new(),
            budgets_open: !app_state::settings(cx).sections_collapsed,
            _data: cx.observe_global_in::<AppData>(window, |this: &mut Self, _, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
        };
        page.refresh(cx);
        page
    }

    fn period(&self) -> RecapPeriod {
        self.filter
            .period
            .unwrap_or(RecapPeriod::Year(dates::today().year()))
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        if self
            .filter
            .owner
            .is_some_and(|owner| snapshot.holder_name(owner).is_none())
        {
            self.filter.owner = None;
        }
        self.years = recap::recap_years(&snapshot);
        self.recap = recap::recap(&snapshot, self.period(), self.filter.owner, dates::today());
        cx.notify();
    }

    fn set_filter(&mut self, filter: RecapFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.refresh(cx);
    }

    /// "Net au 01/01/2025", "Net au 15/06/2025", net evolution.
    fn render_kpis(&self, recap: &Recap, cx: &App) -> Div {
        let locale = locale(cx);
        let net_tile = |label_key: &str, date: Date, worth: &NetWorth| {
            let label = rust_i18n::t!(label_key, date = format::date(date, locale)).into_owned();
            let detail = rust_i18n::t!(
                "recap.gross_debts",
                gross = format::money(worth.gross, locale),
                debts = format::money(worth.debts(), locale)
            )
            .into_owned();
            kpi::kpi_tile(cx, label, worth.net, None).child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(detail),
            )
        };
        let start = net_tile("recap.net_at", recap.start, &recap.net_worth_start);
        let end = net_tile("recap.net_at", recap.end, &recap.net_worth_end);
        let diff = recap.net_worth_end.net - recap.net_worth_start.net;
        let start_net = recap.net_worth_start.net;
        let pct = (!start_net.is_zero()).then(|| diff.to_f64() / start_net.to_f64().abs() * 100.);
        let evolution = kpi::hero_tile(cx, tr("recap.net_evolution"), diff, None)
            .child(h_flex().child(values::percent_colored(cx, pct).text_sm()));
        kpi::kpi_row([start, end, evolution])
    }

    /// Income, current spending and savings (monthly average and total), what the savings are
    /// made of, and the net asset purchases beside them.
    fn render_in_out(&self, recap: &Recap, cx: &App) -> Div {
        let in_out = &recap.in_out;
        let locale = locale(cx);
        let rows = vec![
            vec![
                cell_text(tr("recap.income")),
                values::money(cx, in_out.income_monthly).into_any_element(),
                values::money(cx, in_out.income).into_any_element(),
            ],
            vec![
                cell_text(tr("recap.spending")),
                values::money(cx, in_out.spending_monthly).into_any_element(),
                values::money(cx, in_out.spending).into_any_element(),
            ],
        ];
        let savings_label = match in_out.savings_rate {
            Some(rate) => rust_i18n::t!(
                "recap.savings_rate",
                rate = format::percent(rate, 0, locale)
            )
            .into_owned()
            .into(),
            None => tr("recap.savings"),
        };
        let footer = vec![
            cell_text(savings_label),
            values::money_colored(cx, in_out.savings_monthly).into_any_element(),
            values::money_colored(cx, in_out.savings).into_any_element(),
        ];
        let table = mini_table(
            cx,
            &[
                flex_col(tr("recap.item")),
                num_col(tr("recap.per_month"), 105.),
                num_col(tr("recap.total"), 115.),
            ],
            rows,
            Some(footer),
        );
        // What the savings are made of (part of the total above), and the asset purchases.
        let muted = cx.theme().muted_foreground;
        let line = |label: SharedString, amount: Money| {
            h_flex()
                .gap_2()
                .justify_between()
                .text_sm()
                .child(div().text_color(muted).child(label))
                .child(values::money(cx, amount))
        };
        let mut details = v_flex().gap_1();
        if !in_out.loan_principal.is_zero() {
            details = details.child(line(tr("recap.loan_principal"), in_out.loan_principal));
        }
        if !in_out.assets_bought.is_zero() {
            details = details.child(line(tr("recap.assets_bought"), in_out.assets_bought));
        }
        layout::card(
            cx,
            Some(tr("recap.in_out")),
            v_flex().gap_2().child(table).child(details),
        )
    }

    /// Accounts, assets, loans, then the total (the net worth when there are loans).
    fn render_by_kind(&self, recap: &Recap, cx: &App) -> Div {
        let rows = recap
            .by_kind
            .iter()
            .map(|(kind, group)| evolution_row(cx, tr(kind.i18n_key()), group))
            .collect();
        let table = mini_table(
            cx,
            &evolution_headers(),
            rows,
            Some(evolution_row(cx, total_label(recap), &recap.total)),
        );
        layout::card(cx, Some(tr("recap.by_kind")), table)
    }

    /// One line per account or asset type (and loans), link to the holdings.
    fn render_by_type(&self, recap: &Recap, cx: &App) -> Div {
        let rows = recap
            .by_kind_type
            .iter()
            .map(|(key, group)| evolution_row(cx, tr(key.i18n_key()), group))
            .collect();
        let table = mini_table(cx, &evolution_headers(), rows, None);
        let filter = RecapFilter {
            period: Some(self.period()),
            owner: self.filter.owner,
        };
        let details = Button::new("recap-holdings")
            .label(tr("recap.see_details"))
            .ghost()
            .small()
            .on_click(move |_, _, cx| app_state::navigate_to(Route::RecapHoldings { filter }, cx));
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("recap.by_type")))
                        .child(details),
                )
                .child(table),
        )
    }

    /// One foldable line per budget: share of the months under the budget, totals; unfolded:
    /// the months.
    fn render_budgets(&self, recap: &Recap, cx: &mut Context<Self>) -> Option<Div> {
        if recap.budgets.is_empty() {
            return None;
        }
        let mut list = v_flex().gap_1();
        for summary in &recap.budgets {
            list = list.child(self.render_budget(summary, cx));
        }
        let manage = Button::new("recap-manage-budgets")
            .label(tr("cashflow.manage"))
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminBudgets, cx));
        let page = cx.entity().downgrade();
        Some(layout::collapsible_card(
            cx,
            "recap-budgets",
            tr("recap.budgets"),
            self.budgets_open,
            move |_, cx| {
                let _ = page.update(cx, |this, cx| {
                    this.budgets_open = !this.budgets_open;
                    cx.notify();
                });
            },
            Some(manage.into_any_element()),
            list,
        ))
    }

    fn render_budget(&self, summary: &BudgetYearSummary, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let name: SharedString = snapshot.category(summary.category_id).map_or_else(
            || tr("category.none"),
            |category| category.name.clone().into(),
        );
        let open = self.expanded.contains(&summary.category_id);
        let (success, danger, muted_foreground) = (
            cx.theme().success,
            cx.theme().danger,
            cx.theme().muted_foreground,
        );
        let under = rust_i18n::t!(
            "recap.months_under",
            under = summary.months_under,
            count = summary.months_evaluated
        )
        .into_owned();
        let totals = format!(
            "{} / {}",
            format::money(summary.total_actual, locale),
            format::money(summary.total_budget, locale)
        );
        // Green: months under the budget; red: months over it.
        let bar = h_flex()
            .w(px(160.))
            .h_2()
            .rounded_full()
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(relative(
                        summary.months_under as f32 / summary.months_evaluated.max(1) as f32,
                    ))
                    .bg(success),
            )
            .child(div().h_full().flex_1().bg(danger));
        let category_id = summary.category_id;
        let header = h_flex()
            .id(ElementId::NamedInteger("budget".into(), category_id as u64))
            .gap_3()
            .px_2()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .hover(|style| style.bg(cx.theme().muted))
            .child(
                Icon::new(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .small()
                .text_color(muted_foreground),
            )
            .child(div().w(px(180.)).truncate().child(name))
            .child(bar)
            .child(div().flex_1().text_color(muted_foreground).child(under))
            .child(div().font_features(values::tabular_numbers()).child(totals))
            .child(values::money_colored(cx, summary.total_diff).w(px(110.)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded.remove(&category_id) {
                    this.expanded.insert(category_id);
                }
                cx.notify();
            }));
        let mut block = v_flex().child(header);
        if open {
            block = block.child(div().pl_8().pb_2().child(budget_months(summary, cx)));
        }
        block
    }
}

impl Render for RecapPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = filter_bar(&self.years, self.filter, self.period(), cx, {
            let page = cx.entity().downgrade();
            move |filter, cx| {
                let _ = page.update(cx, |this, cx| this.set_filter(filter, cx));
            }
        });
        let content: AnyElement = match self.recap.clone() {
            None => feedback::empty_state(
                cx,
                IconName::CalendarRange,
                tr("recap.empty"),
                tr("recap.empty_text"),
                None,
            )
            .into_any_element(),
            Some(recap) => {
                let kpis = self.render_kpis(&recap, cx);
                let in_out = self.render_in_out(&recap, cx);
                let by_kind = self.render_by_kind(&recap, cx);
                let budgets = self.render_budgets(&recap, cx);
                let by_type = self.render_by_type(&recap, cx);
                v_flex()
                    .gap_4()
                    .child(kpis)
                    .child(layout::grid2_weighted(window, in_out, by_kind, 2., 3.))
                    .children(budgets)
                    .child(by_type)
                    .into_any_element()
            }
        };
        layout::page(cx, tr("nav.recap"), actions, content)
    }
}

/// Years ("Tous" + each year with data) and owners; shared with the Holdings page.
pub fn filter_bar(
    years: &[i16],
    filter: RecapFilter,
    period: RecapPeriod,
    cx: &App,
    on_change: impl Fn(RecapFilter, &mut App) + 'static,
) -> Div {
    let on_change = std::rc::Rc::new(on_change);
    let selected = match period {
        RecapPeriod::All => None,
        RecapPeriod::Year(year) => Some(year),
    };
    let on_year = on_change.clone();
    let shown = years.last().copied().unwrap_or(dates::today().year());
    let years = filters::year_nav(years, selected, shown, move |year, _, cx| {
        let period = match year {
            Some(year) => RecapPeriod::Year(*year),
            None => RecapPeriod::All,
        };
        on_year(
            RecapFilter {
                period: Some(period),
                ..filter
            },
            cx,
        )
    });
    let owners = filters::owner_filter(cx, filter.owner, move |owner: &Option<Holder>, _, cx| {
        on_change(
            RecapFilter {
                owner: *owner,
                period: Some(period),
            },
            cx,
        )
    });
    h_flex().gap_6().child(years).child(owners)
}

/// Mois | Réalisé | Budget | Écart | Avancement; months over the budget on a light red.
fn budget_months(summary: &BudgetYearSummary, cx: &App) -> Div {
    let locale = locale(cx);
    let (muted, success, danger) = (cx.theme().muted, cx.theme().success, cx.theme().danger);
    let rows: Vec<Vec<AnyElement>> = summary
        .months
        .iter()
        .map(|status| {
            let pct = if status.budget.is_positive() {
                status.actual.cents() * 100 / status.budget.cents()
            } else {
                0
            };
            let bar = h_flex()
                .gap_2()
                .child(
                    div().flex_1().h_2().rounded_full().bg(muted).child(
                        div()
                            .h_full()
                            .rounded_full()
                            .w(relative((pct as f32 / 100.).min(1.)))
                            .bg(if status.over { danger } else { success }),
                    ),
                )
                .child(
                    div()
                        .w_12()
                        .text_right()
                        .text_xs()
                        .child(format!("{pct} %")),
                );
            vec![
                cell_text(format::month_label(status.month, locale).into()),
                values::money(cx, status.actual).into_any_element(),
                values::money(cx, status.budget).into_any_element(),
                values::money_colored(cx, status.diff).into_any_element(),
                bar.into_any_element(),
            ]
        })
        .collect();
    let over: Vec<bool> = summary.months.iter().map(|status| status.over).collect();
    mini_table_highlight(
        cx,
        &[
            flex_col(tr("recap.month")),
            num_col(tr("cashflow.spent"), 110.),
            num_col(tr("cashflow.budget_target"), 110.),
            num_col(tr("cashflow.difference"), 110.),
            num_col(tr("cashflow.progress"), 200.),
        ],
        rows,
        &over,
    )
}

fn evolution_headers() -> [MiniColumn; 4] {
    [
        flex_col(tr("recap.label")),
        num_col(tr("recap.amounts"), 250.),
        num_col(tr("cashflow.difference"), 115.),
        num_col(tr("recap.pct"), 65.),
    ]
}

fn evolution_row(cx: &App, label: SharedString, group: &GroupEvolution) -> Vec<AnyElement> {
    vec![
        cell_text(label),
        values::evolution(cx, group.first_value, group.last_value).into_any_element(),
        values::money_colored(cx, group.diff).into_any_element(),
        values::percent_colored(cx, group.pct).into_any_element(),
    ]
}

fn cell_text(text: SharedString) -> AnyElement {
    div().truncate().child(text).into_any_element()
}

/// "Total (net)" when loans are counted (the total is then the net worth), else "Total".
pub fn total_label(recap: &Recap) -> SharedString {
    if recap
        .by_kind
        .iter()
        .any(|(kind, _)| *kind == recap::EntityKind::Loan)
    {
        tr("recap.total_net")
    } else {
        tr("recap.total")
    }
}
