//! Frais fixes (RUST/22-frais-fixes.md): calendar of the month for the chosen categories (fixed
//! charges by default), each payment with its total since January 1st; recap per category.

use std::collections::BTreeSet;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use paraige_core::analytics::recurring::{
    RecurringFilter, RecurringMonth, default_recurring_categories, recurring_month,
};
use paraige_core::ids::{AccountId, CategoryId};
use paraige_core::ownership::Holder;
use paraige_core::{Money, YearMonth, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::ui::forms::{self, Choice, ChoiceSelect};
use crate::ui::mini_table::{flex_col, mini_table, num_col};
use crate::ui::{filters, layout, locale, tx_details, values};
use crate::{NextMonth, PreviousMonth};

/// Minimum height of a week of the calendar.
const MIN_WEEK_HEIGHT: f32 = 80.;

pub struct RecurringPage {
    month: YearMonth,
    owner: Option<Holder>,
    /// The owner filter was changed on the page: it no longer follows the default choice.
    owner_chosen: bool,
    account: Option<AccountId>,
    account_select: ChoiceSelect,
    /// Category to add to the selection.
    add_select: ChoiceSelect,
    view: RecurringMonth,
    key: ViewKey,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _select_subscriptions: Vec<Subscription>,
}

/// The categories chosen (setting), or the fixed charges.
fn selected_categories(cx: &App) -> BTreeSet<CategoryId> {
    match &app_state::settings(cx).recurring_categories {
        Some(ids) => ids.iter().copied().collect(),
        None => default_recurring_categories(&app_state::data(cx).snapshot),
    }
}

fn save_categories(categories: Option<BTreeSet<CategoryId>>, cx: &mut App) {
    let mut settings = app_state::settings(cx).clone();
    settings.recurring_categories = categories.map(|set| set.into_iter().collect());
    app_state::save_settings(settings, cx);
}

impl RecurringPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let empty = forms::choice_select(Vec::new(), None, window, cx);
        let mut page = RecurringPage {
            month: YearMonth::current(),
            owner: crate::ui::filters::default_holder(cx),
            owner_chosen: false,
            account: None,
            account_select: empty.clone(),
            add_select: empty,
            view: recurring_month(
                &app_state::data(cx).snapshot,
                YearMonth::current(),
                &RecurringFilter::default(),
            ),
            key: app_state::view_key(cx),
            focus_handle,
            _subscriptions: vec![cx.observe_global_in::<AppData>(
                window,
                |this: &mut Self, window, cx| {
                    // New data, language or category selection.
                    this.key = app_state::view_key(cx);
                    this.rebuild_selects(window, cx);
                    this.refresh(cx);
                },
            )],
            _select_subscriptions: Vec::new(),
        };
        page.rebuild_selects(window, cx);
        page.refresh(cx);
        page
    }

    fn rebuild_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        self.account_select = forms::choice_select(
            forms::account_filter_choices(&snapshot, dates::today(), locale(cx)),
            Some(self.account),
            window,
            cx,
        );
        let selected = selected_categories(cx);
        let addable: Vec<Choice> = snapshot
            .categories
            .iter()
            .filter(|category| !selected.contains(&category.id))
            .map(|category| Choice::new(category.name.clone(), Some(category.id)))
            .collect();
        self.add_select = forms::choice_select(addable, None, window, cx);
        self._select_subscriptions = vec![
            cx.subscribe_in(
                &self.account_select,
                window,
                |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                    if let SelectEvent::Confirm(Some(account)) = event {
                        this.account = *account;
                        this.refresh(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.add_select,
                window,
                |_, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                    if let SelectEvent::Confirm(Some(Some(category))) = event {
                        let mut categories = selected_categories(cx);
                        categories.insert(*category);
                        save_categories(Some(categories), cx);
                    }
                },
            ),
        ];
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        // Until changed on the page, the filter follows the default choice: the page may have
        // opened before the data was loaded (Home, at start).
        if !self.owner_chosen {
            self.owner = crate::ui::filters::default_holder(cx);
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        let filter = RecurringFilter {
            owner: self.owner,
            account: self.account,
            categories: selected_categories(cx),
        };
        self.view = recurring_month(&snapshot, self.month, &filter);
        cx.notify();
    }

    fn set_month(&mut self, month: YearMonth, cx: &mut Context<Self>) {
        self.month = month;
        self.refresh(cx);
    }

    /// Chips of the chosen categories, "add" select, shortcuts.
    fn render_categories(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let selected = selected_categories(cx);
        let mut chips = h_flex().flex_wrap().gap_1().items_center();
        for category in snapshot
            .categories
            .iter()
            .filter(|category| selected.contains(&category.id))
        {
            let id = category.id;
            chips = chips.child(
                Button::new(ElementId::NamedInteger("recurring-chip".into(), id as u64))
                    .label(format!("{} ×", category.name))
                    .xsmall()
                    .on_click(move |_, _, cx| {
                        let mut categories = selected_categories(cx);
                        categories.remove(&id);
                        save_categories(Some(categories), cx);
                    }),
            );
        }
        let all: BTreeSet<CategoryId> = snapshot.categories.iter().map(|c| c.id).collect();
        let shortcuts = h_flex()
            .gap_1()
            .child(
                Button::new("recurring-fixed")
                    .label(tr("recurring.fixed_charges"))
                    .ghost()
                    .xsmall()
                    .on_click(|_, _, cx| save_categories(None, cx)),
            )
            .child(
                Button::new("recurring-all")
                    .label(tr("recurring.all"))
                    .ghost()
                    .xsmall()
                    .on_click(move |_, _, cx| save_categories(Some(all.clone()), cx)),
            )
            .child(
                Button::new("recurring-none")
                    .label(tr("recurring.none"))
                    .ghost()
                    .xsmall()
                    .on_click(|_, _, cx| save_categories(Some(BTreeSet::new()), cx)),
            );
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("recurring.categories")),
                    )
                    .child(shortcuts),
            )
            .child(
                chips.child(
                    div().w(px(200.)).child(
                        Select::new(&self.add_select)
                            .small()
                            .placeholder(tr("recurring.add_category")),
                    ),
                ),
            )
    }

    fn render_calendar(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let today = dates::today();
        let mut header = h_flex();
        for index in 0..7 {
            header = header.child(
                div()
                    .flex_1()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().table_head_foreground)
                    .child(format::weekday_short(index, locale)),
            );
        }
        let mut calendar = v_flex()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .overflow_hidden()
            .child(header.bg(cx.theme().table_head));
        for (week_index, week) in self.view.weeks.iter().enumerate() {
            let mut row = h_flex()
                .items_stretch()
                .min_h(px(MIN_WEEK_HEIGHT))
                .border_t_1()
                .border_color(cx.theme().border);
            for (day_index, day) in week.iter().enumerate() {
                let mut cell = v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .p_1()
                    .when_border(day_index > 0, cx);
                let Some(date) = day.date else {
                    row = row.child(cell.bg(cx.theme().muted.opacity(0.4)));
                    continue;
                };
                let is_today = date == today;
                let number = div()
                    .text_xs()
                    .font_weight(if is_today {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if is_today {
                        cx.theme().primary
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(date.day().to_string());
                if is_today {
                    cell = cell.bg(cx.theme().primary.opacity(0.06));
                }
                cell = cell.child(number);
                for (item_index, item) in day.items.iter().enumerate() {
                    let Some(tx) = snapshot.txs.get(item.tx_id) else {
                        continue;
                    };
                    let bank = snapshot
                        .account(tx.account_id)
                        .and_then(|account| account.bank_id)
                        .and_then(|bank| snapshot.bank(bank))
                        .map(|bank| bank.name.clone())
                        .unwrap_or_else(|| {
                            snapshot
                                .account(tx.account_id)
                                .map(|account| account.name.clone())
                                .unwrap_or_default()
                        });
                    let tx_id = item.tx_id;
                    let id = (week_index * 7 + day_index) * 100 + item_index;
                    let hover = cx.theme().accent;
                    cell = cell.child(
                        v_flex()
                            .id(ElementId::NamedInteger("recurring-item".into(), id as u64))
                            .p_1()
                            .rounded_sm()
                            .bg(cx.theme().secondary)
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .text_xs()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .justify_between()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(bank),
                                    )
                                    .child(values::money_colored(cx, item.amount)),
                            )
                            .child(div().truncate().child(tx.description.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(
                                        rust_i18n::t!(
                                            "recurring.ytd",
                                            amount = format::money(item.ytd_total, locale)
                                        )
                                        .into_owned(),
                                    ),
                            )
                            .tooltip({
                                let text = SharedString::from(tx.description.clone());
                                move |window, cx| Tooltip::new(text.clone()).build(window, cx)
                            })
                            .on_click(move |_, window, cx| {
                                tx_details::open(tx_id, None, window, cx)
                            }),
                    );
                }
                row = row.child(cell);
            }
            calendar = calendar.child(row);
        }
        calendar
    }

    fn render_recap(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let money = |amount: Money| values::money(cx, amount).into_any_element();
        let rows: Vec<Vec<AnyElement>> = self
            .view
            .recap
            .iter()
            .map(|row| {
                let name = snapshot
                    .category(row.category_id)
                    .map(|category| category.name.clone())
                    .unwrap_or_default();
                vec![
                    div().truncate().child(name).into_any_element(),
                    money(row.month_total),
                    money(row.previous_month_total),
                    money(row.ytd_total),
                ]
            })
            .collect();
        let footer = vec![
            div().child(tr("common.total")).into_any_element(),
            money(self.view.month_total),
            money(self.view.previous_month_total),
            money(self.view.ytd_total),
        ];
        let body: AnyElement = if rows.is_empty() {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("recurring.empty"))
                .into_any_element()
        } else {
            mini_table(
                cx,
                &[
                    flex_col(tr("transactions.category")),
                    num_col(tr("recurring.month"), 120.),
                    num_col(tr("recurring.previous_month"), 140.),
                    num_col(tr("recurring.year"), 140.),
                ],
                rows,
                Some(footer),
            )
            .into_any_element()
        };
        layout::card(cx, Some(tr("recurring.recap")), body)
    }
}

/// Small helper: a left border between the days of a week.
trait WhenBorder {
    fn when_border(self, border: bool, cx: &App) -> Self;
}

impl WhenBorder for Div {
    fn when_border(self, border: bool, cx: &App) -> Self {
        if border {
            self.border_l_1().border_color(cx.theme().border)
        } else {
            self
        }
    }
}

impl Render for RecurringPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let actions = h_flex().gap_6().child(month_nav);
        let categories = self.render_categories(cx);
        let filters_body = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_6()
                    .items_center()
                    .flex_wrap()
                    .child(owners)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr("accounts.account")),
                            )
                            .child(
                                div()
                                    .w(px(260.))
                                    .child(Select::new(&self.account_select).small()),
                            ),
                    ),
            )
            .child(categories);
        let filters_card = layout::card(cx, None, filters_body);
        let calendar = self.render_calendar(cx);
        let recap = self.render_recap(cx);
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
            .child(layout::page(
                cx,
                tr("nav.recurring"),
                actions,
                v_flex()
                    .gap_4()
                    .child(filters_card)
                    .child(calendar)
                    .child(recap),
            ))
    }
}
