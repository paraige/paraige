//! All transactions: search, filter, sort, change categories one by one or in bulk, details
//! (RUST/10-mouvements.md). First page that writes to the database.

use std::collections::BTreeSet;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::calendar::Date as CalendarDate;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Task, Window, div, px,
};
use paraige_core::analytics::tx_query::{self, CategoryFilter, TxFilter, TxSort, TxSummary};
use paraige_core::ids::TxId;
use paraige_core::ownership::Holder;
use paraige_core::{Date, Money, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::ui::forms::{self, Choice, ChoiceSelect, UNCATEGORIZED_CHOICE};
use crate::ui::tx_list::{TxList, TxListOptions};
use crate::ui::{layout, locale, tx_actions, tx_details, values};

/// Wait after the last keystroke before searching.
const SEARCH_DELAY: Duration = Duration::from_millis(150);

pub struct TransactionsPage {
    filter: TxFilter,
    summary: TxSummary,
    selection: BTreeSet<TxId>,
    list: Entity<TableState<TxList>>,
    widgets: FilterWidgets,
    /// Category chosen in the selection bar.
    bulk_category: ChoiceSelect,
    /// Data and language the list and the selects were built with.
    key: ViewKey,
    pending_search: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// The filter fields (GPUI entities, created once).
struct FilterWidgets {
    owner: ChoiceSelect,
    account: ChoiceSelect,
    category: ChoiceSelect,
    from: Entity<DatePickerState>,
    to: Entity<DatePickerState>,
    text: Entity<InputState>,
    min: Entity<InputState>,
    max: Entity<InputState>,
    min_invalid: bool,
    max_invalid: bool,
}

impl TransactionsPage {
    pub fn new(filter: Option<TxFilter>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = filter.unwrap_or_else(|| default_filter(cx));
        let page = cx.entity().downgrade();
        let on_selection = page.clone();
        let list = TxList::new(TxListOptions::default())
            .on_selection(move |selection, _, cx| {
                let selection = selection.clone();
                let _ = on_selection.update(cx, |this, cx| {
                    this.selection = selection;
                    cx.notify();
                });
            })
            .on_activate(move |tx_id, window, cx| {
                let _ = page.update(cx, |this, cx| this.open_details(tx_id, window, cx));
            })
            .into_state(window, cx);

        let widgets = build_widgets(&filter, window, cx);
        let bulk_category = forms::choice_select(
            forms::category_choices(&app_state::data(cx).snapshot),
            None,
            window,
            cx,
        );
        let mut subscriptions =
            vec![
                cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                    if app_state::view_key(cx) != this.key {
                        this.on_new_data(window, cx);
                    }
                    cx.notify();
                }),
            ];
        subscriptions.extend(subscribe_widgets(&widgets, window, cx));

        let mut page = TransactionsPage {
            filter,
            summary: TxSummary::default(),
            selection: BTreeSet::new(),
            list,
            widgets,
            bulk_category,
            key: app_state::view_key(cx),
            pending_search: None,
            _subscriptions: subscriptions,
        };
        page.refresh(cx);
        page
    }

    /// Runs the query and updates the list and the summary.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let ids = tx_query::query(&snapshot, &self.filter, TxSort::default());
        self.summary = tx_query::summarize(&snapshot, &ids, self.filter.owner);
        let owner = self.filter.owner;
        self.list.update(cx, |state, cx| {
            state.delegate_mut().set_rows(snapshot, ids, owner);
            state.refresh(cx);
        });
        self.selection = self.list.read(cx).delegate().selection().clone();
        cx.notify();
    }

    /// New snapshot or language: rebuild the selects (their options), then rerun the query.
    fn on_new_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key = app_state::view_key(cx);
        let snapshot = app_state::data(cx).snapshot.clone();
        let today = dates::today();
        let locale = locale(cx);
        let category = match self.filter.category {
            CategoryFilter::Any => None,
            CategoryFilter::Uncategorized => Some(UNCATEGORIZED_CHOICE),
            CategoryFilter::Is(id) => Some(id),
        };
        self.widgets.owner = forms::choice_select(
            forms::owner_filter_choices(&snapshot, app_state::settings(cx)),
            Some(self.filter.owner.map(Holder::to_choice)),
            window,
            cx,
        );
        self.widgets.account = forms::choice_select(
            forms::account_filter_choices(&snapshot, today, locale),
            Some(self.filter.account),
            window,
            cx,
        );
        self.widgets.category = forms::choice_select(
            forms::category_filter_choices(&snapshot),
            Some(category),
            window,
            cx,
        );
        self.bulk_category =
            forms::choice_select(forms::category_choices(&snapshot), None, window, cx);
        self._subscriptions.truncate(1);
        let subscriptions = subscribe_widgets(&self.widgets, window, cx);
        self._subscriptions.extend(subscriptions);
        self.refresh(cx);
    }

    fn on_select(&mut self, which: SelectField, value: Option<i64>, cx: &mut Context<Self>) {
        match which {
            SelectField::Owner => self.filter.owner = value.map(Holder::from_choice),
            SelectField::Account => self.filter.account = value,
            SelectField::Category => {
                self.filter.category = match value {
                    None => CategoryFilter::Any,
                    Some(UNCATEGORIZED_CHOICE) => CategoryFilter::Uncategorized,
                    Some(id) => CategoryFilter::Is(id),
                }
            }
        }
        self.refresh(cx);
    }

    fn on_text_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Replacing the task cancels the previous wait: only the last keystroke searches.
        self.pending_search = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.filter.text = this.widgets.text.read(cx).value().to_string();
                this.refresh(cx);
            });
        }));
    }

    fn on_amount_changed(&mut self, is_min: bool, cx: &mut Context<Self>) {
        let input = if is_min {
            &self.widgets.min
        } else {
            &self.widgets.max
        };
        let text = input.read(cx).value();
        // Invalid input: red border, bound ignored.
        let (value, invalid) = if text.trim().is_empty() {
            (None, false)
        } else {
            match Money::parse_user_input(&text) {
                Ok(money) => (Some(money), false),
                Err(_) => (None, true),
            }
        };
        if is_min {
            self.filter.min = value;
            self.widgets.min_invalid = invalid;
        } else {
            self.filter.max = value;
            self.widgets.max_invalid = invalid;
        }
        self.refresh(cx);
    }

    fn on_date_changed(&mut self, is_from: bool, date: Option<Date>, cx: &mut Context<Self>) {
        if is_from {
            self.filter.from = date;
        } else {
            self.filter.to = date;
        }
        self.refresh(cx);
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = default_filter(cx);
        self.widgets = build_widgets(&self.filter, window, cx);
        self._subscriptions.truncate(1);
        let subscriptions = subscribe_widgets(&self.widgets, window, cx);
        self._subscriptions.extend(subscriptions);
        self.refresh(cx);
    }

    fn apply_bulk_category(&mut self, cx: &mut Context<Self>) {
        let Some(category) = forms::selected_value(&self.bulk_category, cx) else {
            return; // nothing chosen yet
        };
        let ids: Vec<TxId> = self.selection.iter().copied().collect();
        tx_actions::apply_category(ids, category, cx);
    }

    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.list.update(cx, |state, cx| {
            state.delegate_mut().clear_selection();
            cx.notify();
        });
        self.selection.clear();
        cx.notify();
    }

    /// Fills the text filter with the label without digits (similar transactions).
    fn search_similar(&mut self, description: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = tx_query::similar_text(description);
        self.widgets
            .text
            .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        self.filter.text = text;
        self.refresh(cx);
    }

    /// Side panel with every detail of a transaction and its category; "Mouvements
    /// similaires" searches its label on this page.
    fn open_details(&mut self, tx_id: TxId, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        tx_details::open(
            tx_id,
            Some(std::rc::Rc::new(
                move |description: String, window: &mut Window, cx: &mut App| {
                    let _ =
                        page.update(cx, |this, cx| this.search_similar(&description, window, cx));
                },
            )),
            window,
            cx,
        );
    }

    fn render_filters(&self, cx: &mut Context<Self>) -> Div {
        let widgets = &self.widgets;
        let amount_input = |state: &Entity<InputState>, invalid: bool, cx: &App| {
            let input = Input::new(state).small();
            let field = div().w_32().child(input);
            if invalid {
                field
                    .border_1()
                    .rounded_md()
                    .border_color(cx.theme().danger)
            } else {
                field
            }
        };
        let labelled = |label: SharedString, field: Div| {
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(field)
        };
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .items_end()
                    // Nothing to choose besides "Tous" (a single owner…): no select.
                    .children(
                        (!crate::ui::filters::holder_choices(
                            &app_state::data(cx).snapshot,
                            app_state::settings(cx),
                        )
                        .is_empty())
                        .then(|| {
                            labelled(
                                tr("transactions.owner"),
                                div().w_40().child(Select::new(&widgets.owner).small()),
                            )
                        }),
                    )
                    .child(labelled(
                        tr("accounts.account"),
                        div().w_64().child(Select::new(&widgets.account).small()),
                    ))
                    .child(labelled(
                        tr("transactions.from"),
                        div().w(px(150.)).child(
                            DatePicker::new(&widgets.from)
                                .small()
                                .cleanable(true)
                                .placeholder(tr("transactions.pick_date")),
                        ),
                    ))
                    .child(labelled(
                        tr("transactions.to"),
                        div().w(px(150.)).child(
                            DatePicker::new(&widgets.to)
                                .small()
                                .cleanable(true)
                                .placeholder(tr("transactions.pick_date")),
                        ),
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_3()
                    .items_end()
                    .child(labelled(
                        tr("transactions.description"),
                        div()
                            .w_64()
                            .child(Input::new(&widgets.text).small().cleanable(true)),
                    ))
                    .child(labelled(
                        tr("transactions.min"),
                        amount_input(&widgets.min, widgets.min_invalid, cx),
                    ))
                    .child(labelled(
                        tr("transactions.max"),
                        amount_input(&widgets.max, widgets.max_invalid, cx),
                    ))
                    .child(labelled(
                        tr("transactions.category"),
                        div().w_48().child(Select::new(&widgets.category).small()),
                    ))
                    .child(
                        Button::new("reset-filters")
                            .label(tr("transactions.reset"))
                            .icon(IconName::Undo2)
                            .ghost()
                            .small()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.reset_filters(window, cx)),
                            ),
                    ),
            )
    }

    /// "1 234 mouvements · Entrées +12 340 € · Sorties −10 210 € · Solde +2 130 €".
    fn render_summary(&self, cx: &App) -> Div {
        let summary = &self.summary;
        let count = format::decimal(paraige_core::Decimal::from(summary.count), 0, locale(cx));
        h_flex()
            .gap_5()
            .text_sm()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(rust_i18n::t!("transactions.count", count = count).into_owned()),
            )
            .child(labelled_amount(
                cx,
                tr("transactions.total_in"),
                summary.total_in,
            ))
            .child(labelled_amount(
                cx,
                tr("transactions.total_out"),
                summary.total_out,
            ))
            .child(labelled_amount(cx, tr("transactions.net"), summary.net))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("transactions.amount_hint")),
            )
    }

    fn render_selection_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.selection.is_empty() {
            return None;
        }
        Some(tx_actions::category_bar(
            cx,
            self.selection.len(),
            &self.bulk_category,
            cx.listener(|this, _, _, cx| this.apply_bulk_category(cx)),
            cx.listener(|this, _, _, cx| this.clear_selection(cx)),
        ))
    }
}

impl Render for TransactionsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The list takes the height left under the filters (at least 320 px).
        let list_height = (window.viewport_size().height - px(330.)).max(px(320.));
        let filters = self.render_filters(cx);
        let summary = self.render_summary(cx);
        let selection_bar = self.render_selection_bar(cx);
        let content = v_flex()
            .size_full()
            .gap_3()
            .child(layout::card(cx, None, filters))
            .child(summary)
            .child(
                div()
                    .h(list_height)
                    .child(DataTable::new(&self.list).stripe(true)),
            )
            .children(selection_bar);
        layout::page(cx, tr("nav.transactions"), div(), content)
    }
}

#[derive(Debug, Clone, Copy)]
enum SelectField {
    Owner,
    Account,
    Category,
}

fn build_widgets(
    filter: &TxFilter,
    window: &mut Window,
    cx: &mut Context<TransactionsPage>,
) -> FilterWidgets {
    let snapshot = app_state::data(cx).snapshot.clone();
    let today = dates::today();
    let locale = locale(cx);
    let category = match filter.category {
        CategoryFilter::Any => None,
        CategoryFilter::Uncategorized => Some(UNCATEGORIZED_CHOICE),
        CategoryFilter::Is(id) => Some(id),
    };
    let date_picker =
        |date: Option<Date>, window: &mut Window, cx: &mut Context<TransactionsPage>| {
            crate::pages::admin_forms::date_input(date, window, cx)
        };
    let amount = |value: Option<Money>, window: &mut Window, cx: &mut Context<TransactionsPage>| {
        let text = value
            .map(|money| format::decimal(money.to_decimal(), 2, locale))
            .unwrap_or_default();
        cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("−50,00")
                .default_value(text)
        })
    };
    FilterWidgets {
        owner: forms::choice_select(
            forms::owner_filter_choices(&snapshot, app_state::settings(cx)),
            Some(filter.owner.map(Holder::to_choice)),
            window,
            cx,
        ),
        account: forms::choice_select(
            forms::account_filter_choices(&snapshot, today, locale),
            Some(filter.account),
            window,
            cx,
        ),
        category: forms::choice_select(
            forms::category_filter_choices(&snapshot),
            Some(category),
            window,
            cx,
        ),
        from: date_picker(filter.from, window, cx),
        to: date_picker(filter.to, window, cx),
        text: cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("transactions.search_placeholder"))
                .default_value(filter.text.clone())
        }),
        min: amount(filter.min, window, cx),
        max: amount(filter.max, window, cx),
        min_invalid: false,
        max_invalid: false,
    }
}

fn subscribe_widgets(
    widgets: &FilterWidgets,
    window: &mut Window,
    cx: &mut Context<TransactionsPage>,
) -> Vec<Subscription> {
    let select = |field: SelectField,
                  entity: &ChoiceSelect,
                  window: &mut Window,
                  cx: &mut Context<TransactionsPage>| {
        cx.subscribe_in(
            entity,
            window,
            move |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                let SelectEvent::Confirm(value) = event;
                this.on_select(field, value.flatten(), cx);
            },
        )
    };
    let date = |is_from: bool,
                entity: &Entity<DatePickerState>,
                window: &mut Window,
                cx: &mut Context<TransactionsPage>| {
        cx.subscribe_in(
            entity,
            window,
            move |this, _, event: &DatePickerEvent, _, cx| {
                let DatePickerEvent::Change(value) = event;
                let date = match value.date() {
                    CalendarDate::Single(date) => date,
                    CalendarDate::Range(start, _) => start,
                };
                this.on_date_changed(is_from, date, cx);
            },
        )
    };
    let amount = |is_min: bool,
                  entity: &Entity<InputState>,
                  window: &mut Window,
                  cx: &mut Context<TransactionsPage>| {
        cx.subscribe_in(entity, window, move |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_amount_changed(is_min, cx);
            }
        })
    };
    vec![
        select(SelectField::Owner, &widgets.owner, window, cx),
        select(SelectField::Account, &widgets.account, window, cx),
        select(SelectField::Category, &widgets.category, window, cx),
        date(true, &widgets.from, window, cx),
        date(false, &widgets.to, window, cx),
        amount(true, &widgets.min, window, cx),
        amount(false, &widgets.max, window, cx),
        cx.subscribe_in(
            &widgets.text,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_text_changed(window, cx);
                }
            },
        ),
    ]
}

fn labelled_amount(cx: &App, label: SharedString, amount: Money) -> Div {
    h_flex()
        .gap_1()
        .child(div().text_color(cx.theme().muted_foreground).child(label))
        .child(values::money_colored(cx, amount))
}

/// No filter, but the owner filter's default choice (Admin › Owners).
fn default_filter(cx: &App) -> TxFilter {
    TxFilter {
        owner: crate::ui::filters::default_holder(cx),
        ..TxFilter::default()
    }
}
