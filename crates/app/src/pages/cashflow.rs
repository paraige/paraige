//! Cash flow of a month: Sankey incomes → Budget → expenses, totals, fixed and other expenses,
//! budget targets, spending per day, drill-down to the transactions (RUST/11-flux.md).

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, FocusHandle, FontWeight, Global, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div, px,
    relative,
};
use paraige_core::analytics::cashflow::{self, CashflowMonth, CategoryKey, FlowItem};
use paraige_core::ids::TxId;
use paraige_core::ownership::Holder;
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, Money, YearMonth, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::charts::{self, Item, SankeyClick, SankeyHit};
use crate::ui::forms::{self, ChoiceSelect};
use crate::ui::tx_list::{TxList, TxListOptions};
use crate::ui::{feedback, filters, kpi, layout, locale, palette, tx_actions, values};
use crate::{NextMonth, PreviousMonth};

/// What the transactions table shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drill {
    Category(CategoryKey),
    /// An "Autres" item: the small categories grouped in that chart.
    Others(Group),
    Day(Date),
}

/// Where an "Autres" item is: one side of the Sankey, or one of the two donuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Incomes,
    Expenses,
    Fixed,
    Other,
}

/// Month shown the last time the page was left, while the app runs (a new Cash flow page
/// opens on it).
struct LastMonth(YearMonth);

impl Global for LastMonth {}

/// Nodes and links of the Sankey, and what a click on each node shows.
#[derive(Clone)]
struct SankeyData {
    nodes: Vec<Item>,
    links: Vec<(usize, usize, f64)>,
    /// Per node; `None` for "Budget", "Épargne" and "Déficit".
    drills: Vec<Option<Drill>>,
}

impl SankeyData {
    /// What a click shows: the clicked node, or the category end of the clicked link.
    fn drill(&self, hit: SankeyHit) -> Option<Drill> {
        match hit {
            SankeyHit::Node(index) => self.drills.get(index).copied().flatten(),
            SankeyHit::Link { source, target } => self
                .drills
                .get(source)
                .copied()
                .flatten()
                .or_else(|| self.drills.get(target).copied().flatten()),
        }
    }
}

/// What the panel next to the Sankey shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Categories,
    Expenses,
}

/// Height of each donut in the side panel.
const DONUT_HEIGHT: f32 = 120.;

pub struct CashflowPage {
    month: YearMonth,
    /// The month was chosen (here or on a previous visit): a data reload keeps it. Otherwise
    /// it follows the last month with transactions (data still loading at startup).
    month_chosen: bool,
    owner: Option<Holder>,
    /// The owner filter was changed on the page: it no longer follows the default choice.
    owner_chosen: bool,
    view: CashflowMonth,
    /// Data and language the cached content was built with.
    key: ViewKey,
    drill: Option<Drill>,
    panel: Panel,
    /// Foldable sections; they start as the setting says (`sections_collapsed`).
    days_open: bool,
    budgets_open: bool,
    list: Entity<TableState<TxList>>,
    selection: BTreeSet<TxId>,
    /// Category chosen in the selection bar of the panel.
    bulk_category: ChoiceSelect,
    focus_handle: FocusHandle,
    _data: Subscription,
}

impl CashflowPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Debug builds: `PARAIGE_START_PAGE=cashflow:2025-03` opens that month (screenshots).
        let remembered = cx.try_global::<LastMonth>().map(|last| last.0);
        let debug_month = std::env::var("PARAIGE_START_PAGE")
            .ok()
            .filter(|_| cfg!(debug_assertions))
            .and_then(|page| {
                page.strip_prefix("cashflow:")
                    .and_then(|month| YearMonth::parse(month).ok())
            });
        let month_chosen = remembered.is_some() || debug_month.is_some();
        let month = remembered
            .or(debug_month)
            .unwrap_or_else(|| default_month(&app_state::data(cx).snapshot));
        let page = cx.entity().downgrade();
        let list = TxList::new(TxListOptions::default())
            .on_selection(move |selection, _, cx| {
                let selection = selection.clone();
                let _ = page.update(cx, |this, cx| {
                    this.selection = selection;
                    cx.notify();
                });
            })
            .into_state(window, cx);
        let snapshot = app_state::data(cx).snapshot.clone();
        let bulk_category =
            forms::choice_select(forms::category_choices(&snapshot), None, window, cx);
        // Arrow keys change the month: the page takes the focus (after the shell, RUST/01).
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        CashflowPage {
            month,
            month_chosen,
            owner: crate::ui::filters::default_holder(cx),
            owner_chosen: false,
            view: cashflow::cashflow_month(&snapshot, month, None),
            key: app_state::view_key(cx),
            drill: None,
            panel: Panel::Categories,
            days_open: !app_state::settings(cx).sections_collapsed,
            budgets_open: !app_state::settings(cx).sections_collapsed,
            list,
            selection: BTreeSet::new(),
            bulk_category,
            focus_handle,
            _data: cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    let snapshot = app_state::data(cx).snapshot.clone();
                    if !this.month_chosen {
                        this.month = default_month(&snapshot);
                    }
                    this.bulk_category =
                        forms::choice_select(forms::category_choices(&snapshot), None, window, cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
        }
    }

    /// Recomputes the month and the drill-down list.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        // Until changed on the page, the filter follows the default choice: the page may have
        // opened before the data was loaded (Home, at start).
        if !self.owner_chosen {
            self.owner = crate::ui::filters::default_holder(cx);
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        if self
            .owner
            .is_some_and(|owner| snapshot.holder_name(owner).is_none())
        {
            self.owner = None;
        }
        self.view = cashflow::cashflow_month(&snapshot, self.month, self.owner);
        let ids = match self.drill {
            Some(Drill::Category(category)) => {
                cashflow::month_category_txs(&snapshot, self.month, &[category], self.owner)
            }
            Some(Drill::Others(group)) => {
                let sankey_colors = category_colors(&self.view);
                let colors = match group {
                    Group::Incomes | Group::Expenses => sankey_colors,
                    Group::Fixed | Group::Other => {
                        donut_colors(self.group_items(group), &sankey_colors)
                    }
                };
                let grouped: Vec<CategoryKey> = self
                    .group_items(group)
                    .iter()
                    .map(|item| item.category)
                    .filter(|category| !colors.contains_key(category))
                    .collect();
                cashflow::month_category_txs(&snapshot, self.month, &grouped, self.owner)
            }
            Some(Drill::Day(date)) => cashflow::day_txs(&snapshot, date, self.owner),
            None => Vec::new(),
        };
        let owner = self.owner;
        self.list.update(cx, |state, cx| {
            state.delegate_mut().set_rows(snapshot, ids, owner);
            state.refresh(cx);
        });
        self.selection = self.list.read(cx).delegate().selection().clone();
        cx.notify();
    }

    fn set_month(&mut self, month: YearMonth, cx: &mut Context<Self>) {
        self.month = month;
        self.month_chosen = true;
        cx.set_global(LastMonth(month));
        // A day of another month means nothing anymore; a category does.
        if matches!(self.drill, Some(Drill::Day(_))) {
            self.drill = None;
        }
        self.refresh(cx);
    }

    /// Opens the panel on `drill`, or closes it when it is already open on it.
    fn set_drill(&mut self, drill: Drill, cx: &mut Context<Self>) {
        self.drill = if self.drill == Some(drill) {
            None
        } else {
            Some(drill)
        };
        self.refresh(cx);
    }

    /// Click handler that opens or folds a section; `flag` picks its field.
    fn toggle(
        &self,
        flag: fn(&mut Self) -> &mut bool,
        cx: &mut Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let page = cx.entity().downgrade();
        move |_, cx| {
            let _ = page.update(cx, |this, cx| {
                let open = flag(this);
                *open = !*open;
                cx.notify();
            });
        }
    }

    fn group_items(&self, group: Group) -> &[FlowItem] {
        match group {
            Group::Incomes => &self.view.incomes,
            Group::Expenses => &self.view.expenses,
            Group::Fixed => &self.view.fixed_expenses,
            Group::Other => &self.view.other_expenses,
        }
    }

    fn apply_bulk_category(&mut self, cx: &mut Context<Self>) {
        if let Some(category) = forms::selected_value(&self.bulk_category, cx) {
            let ids: Vec<TxId> = self.selection.iter().copied().collect();
            tx_actions::apply_category(ids, category, cx);
        }
    }

    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.list.update(cx, |state, cx| {
            state.delegate_mut().clear_selection();
            cx.notify();
        });
        self.selection.clear();
        cx.notify();
    }

    fn render_kpis(&self, cx: &App) -> Div {
        kpi::kpi_row([
            kpi::kpi_tile(cx, tr("cashflow.total_in"), self.view.total_in, None),
            kpi::kpi_tile(cx, tr("cashflow.total_out"), -self.view.total_out, None),
            kpi::hero_tile(cx, tr("cashflow.net"), self.view.net, None),
        ])
    }

    /// Incomes → Budget → expenses. "Excédent" (surplus) or "Déficit" balances the Budget node.
    fn sankey_data(&self, cx: &App) -> SankeyData {
        let snapshot = app_state::data(cx).snapshot.clone();
        let colors = category_colors(&self.view);
        let view = &self.view;
        let mut nodes: Vec<Item> = Vec::new();
        let mut drills: Vec<Option<Drill>> = Vec::new();
        let drill_of = |chart_item: &ChartItem, group: Group| {
            Some(match chart_item.category {
                Some(category) => Drill::Category(category),
                None => Drill::Others(group),
            })
        };
        let mut sources: Vec<(usize, f64)> = Vec::new();
        for chart_item in chart_items(&snapshot, &colors, &view.incomes, cx) {
            sources.push((nodes.len(), chart_item.item.value));
            drills.push(drill_of(&chart_item, Group::Incomes));
            nodes.push(chart_item.item);
        }
        if view.net.is_negative() {
            sources.push((nodes.len(), (-view.net).to_f64()));
            drills.push(None);
            nodes.push(Item {
                label: tr("cashflow.deficit"),
                value: 0.,
                color: cx.theme().danger,
            });
        }
        let budget = nodes.len();
        drills.push(None);
        nodes.push(Item {
            label: tr("cashflow.budget"),
            value: 0.,
            color: cx.theme().muted_foreground,
        });
        let mut links: Vec<(usize, usize, f64)> = sources
            .into_iter()
            .map(|(source, value)| (source, budget, value))
            .collect();
        for chart_item in chart_items(&snapshot, &colors, &view.expenses, cx) {
            links.push((budget, nodes.len(), chart_item.item.value));
            drills.push(drill_of(&chart_item, Group::Expenses));
            nodes.push(chart_item.item);
        }
        if view.net.is_positive() {
            links.push((budget, nodes.len(), view.net.to_f64()));
            drills.push(None);
            nodes.push(Item {
                label: tr("cashflow.saving"),
                value: 0.,
                color: cx.theme().success,
            });
        }
        SankeyData {
            nodes,
            links,
            drills,
        }
    }

    /// The Sankey card: a click on a flow shows its transactions; the expand button opens it
    /// in a large dialog.
    fn render_sankey(&self, cx: &mut Context<Self>) -> Div {
        let data = self.sankey_data(cx);
        let page = cx.entity().downgrade();
        let on_click: SankeyClick = {
            let data = data.clone();
            Rc::new(move |hit, _, cx| {
                if let Some(drill) = data.drill(hit) {
                    let _ = page.update(cx, |this, cx| this.set_drill(drill, cx));
                }
            })
        };
        let empty = data.links.is_empty();
        let body = if empty {
            no_data(cx)
        } else {
            charts::sankey_with(
                cx,
                "cashflow-sankey",
                data.nodes.clone(),
                data.links.clone(),
                charts::CHART_HEIGHT,
                Some(on_click),
            )
        };
        let title = format!(
            "{} — {}",
            tr("cashflow.flows"),
            format::month_label(self.month, locale(cx))
        );
        let page = cx.entity().downgrade();
        let expand = Button::new("sankey-expand")
            .icon(IconName::Maximize2)
            .ghost()
            .small()
            .tooltip(tr("cashflow.enlarge"))
            .disabled(empty)
            .on_click(move |_, window, cx| {
                open_large_sankey(title.clone(), data.clone(), page.clone(), window, cx)
            });
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("cashflow.flows")))
                        .child(expand),
                )
                .child(body),
        )
    }

    /// Next to the Sankey: the list of the categories, or the fixed and other expenses as
    /// donuts. A click on a category, a slice or a legend line shows its transactions.
    fn render_panel(&self, cx: &mut Context<Self>) -> Div {
        let switch = filters::segmented(
            "cashflow-panel",
            vec![
                (Panel::Categories, tr("cashflow.categories")),
                (Panel::Expenses, tr("cashflow.panel_expenses")),
            ],
            self.panel,
            {
                let page = cx.entity().downgrade();
                move |panel, _, cx| {
                    let panel = *panel;
                    let _ = page.update(cx, |this, cx| {
                        this.panel = panel;
                        cx.notify();
                    });
                }
            },
        );
        let body = match self.panel {
            Panel::Categories => self.render_categories(cx),
            Panel::Expenses => self.render_donuts(cx),
        };
        // As high as the Sankey: a long content scrolls instead of pushing the page down.
        let body = div()
            .id("cashflow-panel-body")
            .h(px(charts::CHART_HEIGHT))
            .overflow_y_scroll()
            .child(body);
        layout::card(cx, None, v_flex().gap_3().child(switch).child(body))
    }

    /// Incomes then expenses, with their color and signed amount.
    fn render_categories(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let colors = category_colors(&self.view);
        let mut list = v_flex().gap_0p5();
        for (side, items) in [("in", &self.view.incomes), ("out", &self.view.expenses)] {
            if items.is_empty() {
                continue;
            }
            let title = if side == "in" {
                tr("cashflow.total_in")
            } else {
                tr("cashflow.total_out")
            };
            list = list.child(group_title(cx, title.to_uppercase()));
            for item in items.iter() {
                let amount = if side == "in" {
                    item.amount
                } else {
                    -item.amount
                };
                list = list.child(self.drill_row(
                    ElementId::NamedInteger(
                        format!("category-{side}").into(),
                        item.category.map_or(0, |id| id as u64),
                    ),
                    category_color(&colors, item.category, cx),
                    category_name(&snapshot, item.category),
                    values::money_colored(cx, amount),
                    Drill::Category(item.category),
                    cx,
                ));
            }
        }
        list
    }

    /// "Dépenses fixes" and "Autres dépenses": a clickable donut and its clickable legend each.
    fn render_donuts(&self, cx: &mut Context<Self>) -> Div {
        let fixed = self.render_donut(
            Group::Fixed,
            "cashflow-fixed",
            "cashflow.fixed_expenses",
            cx,
        );
        let other = self.render_donut(
            Group::Other,
            "cashflow-other",
            "cashflow.other_expenses",
            cx,
        );
        h_flex()
            .gap_3()
            .items_start()
            .child(fixed.flex_1().min_w_0())
            .child(other.flex_1().min_w_0())
    }

    fn render_donut(
        &self,
        group: Group,
        id: &'static str,
        title_key: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let flows = self.group_items(group);
        let colors = donut_colors(flows, &category_colors(&self.view));
        let total: Money = flows.iter().map(|item| item.amount).sum();
        let title = v_flex()
            .child(group_title(cx, tr(title_key).to_uppercase()))
            .child(values::money(cx, total).font_weight(FontWeight::SEMIBOLD));
        let items = chart_items(&snapshot, &colors, flows, cx);
        if items.is_empty() {
            return v_flex().gap_1().child(title).child(
                div()
                    .py_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("common.no_data")),
            );
        }
        // Drill of each slice, in the order of the chart items.
        let drills: Vec<Drill> = items
            .iter()
            .map(|chart_item| match chart_item.category {
                Some(category) => Drill::Category(category),
                None => Drill::Others(group),
            })
            .collect();
        let locale = locale(cx);
        let mut legend = v_flex().gap_0p5();
        for (index, (chart_item, drill)) in items.iter().zip(&drills).enumerate() {
            let amount = div()
                .text_color(cx.theme().muted_foreground)
                .font_features(values::tabular_numbers())
                .child(format::money_compact(chart_item.item.value, locale));
            legend = legend.child(self.drill_row(
                ElementId::NamedInteger(id.into(), index as u64),
                chart_item.item.color,
                chart_item.item.label.clone(),
                amount,
                *drill,
                cx,
            ));
        }
        let page = cx.entity().downgrade();
        let donut = charts::clickable_pie(
            cx,
            id,
            items
                .into_iter()
                .map(|chart_item| chart_item.item)
                .collect(),
            DONUT_HEIGHT,
            move |index, _, cx| {
                if let Some(&drill) = drills.get(index) {
                    let _ = page.update(cx, |this, cx| this.set_drill(drill, cx));
                }
            },
        );
        v_flex().gap_1().child(title).child(donut).child(legend)
    }

    /// A line of the panel: color, name, amount, chevron; highlighted when its transactions
    /// are shown, a click shows (or hides) them.
    fn drill_row(
        &self,
        id: ElementId,
        color: Hsla,
        name: SharedString,
        amount: Div,
        drill: Drill,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (muted, muted_foreground) = (cx.theme().muted, cx.theme().muted_foreground);
        let mut row = h_flex()
            .id(id)
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .hover(move |style| style.bg(muted))
            .child(swatch(color))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(amount)
            .on_click(cx.listener(move |this, _, _, cx| this.set_drill(drill, cx)));
        if self.panel == Panel::Categories {
            row = row.child(
                Icon::new(IconName::ChevronRight)
                    .small()
                    .text_color(muted_foreground),
            );
        } else {
            // Two legends side by side: narrower lines.
            row = row.px_1().py_0p5().gap_1p5().text_xs();
        }
        if self.drill == Some(drill) {
            row = row.bg(cx.theme().table_active);
        }
        row
    }

    /// Budget targets: spent, budget, difference, progress (red beyond 100 %).
    fn render_budgets(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.view.budget_lines.is_empty() {
            return None;
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        let (border, muted, muted_foreground) = (
            cx.theme().border,
            cx.theme().muted,
            cx.theme().muted_foreground,
        );
        let (success, danger) = (cx.theme().success, cx.theme().danger);
        let header = h_flex()
            .gap_4()
            .px_2()
            .text_xs()
            .text_color(muted_foreground)
            .child(div().flex_1().child(tr("transactions.category")))
            .child(div().w(px(112.)).text_right().child(tr("cashflow.spent")))
            .child(
                div()
                    .w(px(112.))
                    .text_right()
                    .child(tr("cashflow.budget_target")),
            )
            .child(
                div()
                    .w(px(112.))
                    .text_right()
                    .child(tr("cashflow.difference")),
            )
            .child(div().w_64().child(tr("cashflow.progress")));
        let mut rows = v_flex().gap_1().child(header);
        for line in &self.view.budget_lines {
            let ratio = (line.pct as f32 / 100.).min(1.);
            let bar_color = if line.pct > 100 { danger } else { success };
            rows = rows.child(
                h_flex()
                    .gap_4()
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(border)
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .child(category_name(&snapshot, Some(line.category_id))),
                    )
                    .child(values::money(cx, line.actual).w(px(112.)))
                    .child(values::money(cx, line.budget).w(px(112.)))
                    .child(values::money_colored(cx, line.diff).w(px(112.)))
                    .child(
                        h_flex()
                            .w_64()
                            .gap_2()
                            .child(
                                div().flex_1().h_2().rounded_full().bg(muted).child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(relative(ratio))
                                        .bg(bar_color),
                                ),
                            )
                            .child(
                                div()
                                    .w_12()
                                    .text_right()
                                    .text_xs()
                                    .child(format!("{} %", line.pct)),
                            ),
                    ),
            );
        }
        let manage = Button::new("manage-budgets")
            .label(tr("cashflow.manage"))
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminBudgets, cx));
        let toggle = self.toggle(|this| &mut this.budgets_open, cx);
        Some(layout::collapsible_card(
            cx,
            "cashflow-budgets",
            tr("cashflow.budgets"),
            self.budgets_open,
            toggle,
            Some(manage.into_any_element()),
            rows,
        ))
    }

    /// One square per day, colored by spending level; click: the day's transactions.
    fn render_days(&self, cx: &mut Context<Self>) -> Div {
        let locale = locale(cx);
        let (muted, muted_foreground, primary) = (
            cx.theme().muted,
            cx.theme().muted_foreground,
            cx.theme().primary,
        );
        let mut strip = h_flex().flex_wrap().gap_1();
        for day in &self.view.days {
            let color = if day.level == 0 {
                muted
            } else {
                palette::sequential(day.level, cx)
            };
            let tooltip: SharedString = rust_i18n::t!(
                "cashflow.day_tooltip",
                date = format::date(day.date, locale),
                amount = format::money(day.spent, locale),
                count = day.tx_count
            )
            .into_owned()
            .into();
            let drill = Drill::Day(day.date);
            let mut square = div().size_7().rounded_sm().bg(color);
            if self.drill == Some(drill) {
                square = square.border_2().border_color(primary);
            }
            strip = strip.child(
                v_flex()
                    .id(ElementId::NamedInteger("day".into(), day.date.day() as u64))
                    .items_center()
                    .gap_0p5()
                    .cursor_pointer()
                    .child(square)
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_foreground)
                            .child(day.date.day().to_string()),
                    )
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_drill(drill, cx))),
            );
        }
        let toggle = self.toggle(|this| &mut this.days_open, cx);
        layout::collapsible_card(
            cx,
            "cashflow-days",
            tr("cashflow.days"),
            self.days_open,
            toggle,
            None,
            strip,
        )
    }

    /// Transactions of the chosen category or day, with the bulk category bar.
    fn render_drill(&self, cx: &mut Context<Self>) -> Option<Div> {
        let drill = self.drill?;
        let snapshot = app_state::data(cx).snapshot.clone();
        let title = match drill {
            Drill::Category(category) => format!(
                "{} — {}",
                category_name(&snapshot, category),
                format::month_label(self.month, locale(cx))
            ),
            Drill::Others(group) => {
                let group = match group {
                    Group::Incomes => tr("cashflow.total_in"),
                    Group::Expenses => tr("cashflow.total_out"),
                    Group::Fixed => tr("cashflow.fixed_expenses"),
                    Group::Other => tr("cashflow.other_expenses"),
                };
                format!(
                    "{} ({group}) — {}",
                    tr("common.others"),
                    format::month_label(self.month, locale(cx))
                )
            }
            Drill::Day(date) => format::date(date, locale(cx)),
        };
        let rows = self.list.read(cx).delegate().tx_count();
        let height = ((rows.min(12) + 2) as f32 * 33. + 8.).max(160.);
        let mut body = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .child(layout::section_title(
                        cx,
                        format!("{} : {title}", tr("nav.transactions")),
                    ))
                    .child(
                        Button::new("close-drill")
                            .icon(IconName::X)
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| this.set_drill(drill, cx))),
                    ),
            )
            .child(div().h(px(height)).child(DataTable::new(&self.list)));
        if !self.selection.is_empty() {
            body = body.child(tx_actions::category_bar(
                cx,
                self.selection.len(),
                &self.bulk_category,
                cx.listener(|this, _, _, cx| this.apply_bulk_category(cx)),
                cx.listener(|this, _, _, cx| this.clear_selection(cx)),
            ));
        }
        Some(layout::card(cx, None, body))
    }
}

impl Render for CashflowPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let month_nav = filters::month_nav(
            cx,
            self.month,
            cx.listener(|this, month: &YearMonth, _, cx| this.set_month(*month, cx)),
        );
        let owners = filters::owner_filter(
            cx,
            self.owner,
            cx.listener(|this, owner: &Option<Holder>, _, cx| {
                this.owner = *owner;
                this.owner_chosen = true;
                this.refresh(cx);
            }),
        );
        let actions = h_flex().gap_6().child(month_nav).child(owners);

        let content: AnyElement = if self.view.tx_count == 0 {
            let title = rust_i18n::t!(
                "cashflow.empty",
                month = format::month_label(self.month, locale(cx))
            )
            .into_owned();
            feedback::empty_state(
                cx,
                IconName::ArrowLeftRight,
                title,
                tr("cashflow.empty_text"),
                None,
            )
            .into_any_element()
        } else {
            let kpis = self.render_kpis(cx);
            let sankey = self.render_sankey(cx);
            let panel = self.render_panel(cx);
            let days = self.render_days(cx);
            let drill = self.render_drill(cx);
            let budgets = self.render_budgets(cx);
            // The transactions sit right under what is clicked: panel (just above the days)
            // or day strip.
            v_flex()
                .gap_4()
                .child(kpis)
                .child(layout::grid2_weighted(window, sankey, panel, 2., 1.))
                .child(days)
                .children(drill)
                .children(budgets)
                .into_any_element()
        };

        div()
            .size_full()
            .key_context("Cashflow")
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this, _: &PreviousMonth, _, cx| this.set_month(this.month.prev(), cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextMonth, _, cx| this.set_month(this.month.next(), cx)),
            )
            .child(layout::page(cx, tr("nav.cashflow"), actions, content))
    }
}

/// The Sankey in a dialog almost as large as the window. A click on a flow closes it and shows
/// the transactions on the page.
fn open_large_sankey(
    title: String,
    data: SankeyData,
    page: WeakEntity<CashflowPage>,
    window: &mut Window,
    cx: &mut App,
) {
    let size = window.viewport_size();
    let width = (size.width - px(120.)).max(px(600.));
    let height = (size.height.as_f32() - 220.).max(320.);
    window.open_dialog(cx, move |dialog, _, cx| {
        let on_click: SankeyClick = {
            let (data, page) = (data.clone(), page.clone());
            Rc::new(move |hit, window, cx| {
                if let Some(drill) = data.drill(hit) {
                    window.close_dialog(cx);
                    let _ = page.update(cx, |this, cx| this.set_drill(drill, cx));
                }
            })
        };
        dialog
            .title(title.clone())
            .width(width)
            .margin_top(px(40.))
            .overlay_closable(true)
            .child(charts::sankey_with(
                cx,
                "cashflow-sankey-large",
                data.nodes.clone(),
                data.links.clone(),
                height,
                Some(on_click),
            ))
    });
}

/// Month shown when the page opens for the first time: the last one with transactions.
fn default_month(s: &Snapshot) -> YearMonth {
    s.txs
        .last_date()
        .map_or_else(YearMonth::current, YearMonth::of)
}

fn category_name(s: &Snapshot, category: CategoryKey) -> SharedString {
    match category.and_then(|id| s.category(id)) {
        Some(category) => category.name.clone().into(),
        None => tr("category.none"),
    }
}

/// Categories shown on their own in the charts, per side: the 7 largest. The others are
/// grouped under "Autres" (grey), so that no color is used twice (RUST/00 §7, palette).
const SHOWN_PER_SIDE: usize = palette::SERIES_COUNT - 1;

/// Below this share of its side, a category joins "Autres" in the Sankey: thinner flows would
/// put their labels on top of each other.
const MIN_SANKEY_SHARE: f64 = 0.05;

/// Color index of each category shown on its own. Within a side, the shown categories are
/// ordered by id: a category keeps its color while the amounts of the others change. A category
/// is never on both sides (netting), so incomes and expenses can share the palette.
fn category_colors(view: &CashflowMonth) -> HashMap<CategoryKey, usize> {
    let mut colors = HashMap::new();
    for items in [&view.incomes, &view.expenses] {
        let side_total: f64 = items.iter().map(|item| item.amount.to_f64()).sum();
        let mut keys: Vec<CategoryKey> = items
            .iter()
            .take(SHOWN_PER_SIDE)
            .filter(|item| item.amount.to_f64() >= side_total * MIN_SANKEY_SHARE)
            .map(|item| item.category)
            .collect();
        // Uncategorized (None) last.
        keys.sort_by_key(|key| key.unwrap_or(i64::MAX));
        colors.extend(
            keys.into_iter()
                .enumerate()
                .map(|(index, key)| (key, index)),
        );
    }
    colors
}

/// Colors of a donut: its 7 largest categories on their own, the others grouped. A category
/// colored in the Sankey keeps its color; the other ones take the colors left free in this
/// donut, so that two slices of a donut never share a color.
fn donut_colors(
    items: &[FlowItem],
    sankey_colors: &HashMap<CategoryKey, usize>,
) -> HashMap<CategoryKey, usize> {
    let mut shown: Vec<CategoryKey> = items
        .iter()
        .take(SHOWN_PER_SIDE)
        .map(|item| item.category)
        .collect();
    shown.sort_by_key(|key| key.unwrap_or(i64::MAX));
    let mut colors: HashMap<CategoryKey, usize> = shown
        .iter()
        .filter_map(|key| sankey_colors.get(key).map(|&index| (*key, index)))
        .collect();
    let used: Vec<usize> = colors.values().copied().collect();
    let mut free = (0..palette::SERIES_COUNT).filter(|index| !used.contains(index));
    for key in shown {
        if !colors.contains_key(&key)
            && let Some(index) = free.next()
        {
            colors.insert(key, index);
        }
    }
    colors
}

/// An item of a chart and the category it stands for (`None`: the "Autres" group).
struct ChartItem {
    item: Item,
    category: Option<CategoryKey>,
}

/// The categories in the colors map, then one grey "Autres" item for the rest.
fn chart_items(
    s: &Snapshot,
    colors: &HashMap<CategoryKey, usize>,
    items: &[FlowItem],
    cx: &App,
) -> Vec<ChartItem> {
    let mut shown = Vec::new();
    let mut others = 0.;
    for flow in items {
        match colors.get(&flow.category) {
            Some(&index) => shown.push(ChartItem {
                item: Item {
                    label: category_name(s, flow.category),
                    value: flow.amount.to_f64(),
                    color: palette::series(index, cx),
                },
                category: Some(flow.category),
            }),
            None => others += flow.amount.to_f64(),
        }
    }
    if others > 0. {
        shown.push(ChartItem {
            item: Item {
                label: tr("common.others"),
                value: others,
                color: palette::others(cx),
            },
            category: None,
        });
    }
    shown
}

fn category_color(colors: &HashMap<CategoryKey, usize>, category: CategoryKey, cx: &App) -> Hsla {
    match colors.get(&category) {
        Some(&index) => palette::series(index, cx),
        None => palette::others(cx),
    }
}

fn group_title(cx: &App, title: String) -> Div {
    div()
        .pt_2()
        .pb_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(title)
}

fn swatch(color: Hsla) -> Div {
    div().size_2p5().flex_none().rounded_sm().bg(color)
}

fn no_data(cx: &App) -> Div {
    v_flex()
        .py_8()
        .items_center()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(tr("common.no_data"))
}
