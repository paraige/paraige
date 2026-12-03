//! Vacances (RUST/23-vacances.md): list of the stays with what they cost, and the stay form.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::select::Select;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::analytics::holidays::{HolidaySort, holiday_rows, holiday_years};
use paraige_core::ids::HolidayId;
use paraige_core::model::{Holiday, NewHoliday};
use paraige_core::{Money, dates, format};

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::{date_input, open_sheet, picked_date, text_input};
use crate::ui::forms::{self, Choice, ChoiceSelect};
use crate::ui::mini_table::{flex_col, mini_table_clickable, num_col, text_col};
use crate::ui::{feedback, filters, layout, locale, values};

/// "12/08 → 16/08/2025".
pub fn period_text(holiday: &Holiday, cx: &App) -> String {
    format!(
        "{} → {}",
        values::date_text(cx, holiday.date_from),
        values::date_text(cx, holiday.date_to)
    )
}

/// Bar filled to `pct` % (red beyond 100 %).
pub fn budget_bar(cx: &App, pct: u32, width: f32) -> Div {
    let ratio = (pct as f32 / 100.).min(1.);
    let color = if pct > 100 {
        cx.theme().danger
    } else {
        cx.theme().primary
    };
    div()
        .w(px(width))
        .h_2()
        .rounded_full()
        .bg(cx.theme().muted)
        .child(div().h_full().rounded_full().w(px(width * ratio)).bg(color))
}

/// "−210 €" (red) or "+90 €" (green): what is left of the budget.
pub fn budget_diff_text(cx: &App, diff: Money) -> Div {
    values::money_colored(cx, diff)
}

pub struct HolidaysPage {
    year: Option<i16>,
    sort: HolidaySort,
    search: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl HolidaysPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("holidays.search_placeholder")));
        HolidaysPage {
            year: None,
            sort: HolidaySort::default(),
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
}

impl Render for HolidaysPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let query = self.search.read(cx).value().to_string();
        let rows = holiday_rows(&snapshot, self.year, &query, self.sort, dates::today());
        let page = cx.entity().downgrade();
        let years = filters::year_filter(&holiday_years(&snapshot), self.year, {
            let page = page.clone();
            move |year, _, cx| {
                let year = *year;
                let _ = page.update(cx, |this, cx| {
                    this.year = year;
                    cx.notify();
                });
            }
        });
        let sorts = vec![
            (HolidaySort::DateDesc, tr("holidays.sort_date_desc")),
            (HolidaySort::DateAsc, tr("holidays.sort_date_asc")),
            (HolidaySort::TitleAsc, tr("holidays.sort_title_asc")),
            (HolidaySort::TitleDesc, tr("holidays.sort_title_desc")),
        ];
        let sort = filters::segmented("holiday-sort", sorts, self.sort, move |sort, _, cx| {
            let sort = *sort;
            let _ = page.update(cx, |this, cx| {
                this.sort = sort;
                cx.notify();
            });
        });
        let filters_card = layout::card(
            cx,
            None,
            v_flex().gap_3().child(years).child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .flex_wrap()
                    .child(div().w(px(260.)).child(Input::new(&self.search).small()))
                    .child(sort),
            ),
        );

        let new = Button::new("new-holiday")
            .label(tr("holidays.new"))
            .icon(IconName::Plus)
            .primary()
            .small()
            .on_click(|_, window, cx| HolidayForm::open(None, window, cx));

        let content: AnyElement = if snapshot.holidays.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Plane,
                tr("holidays.empty"),
                tr("holidays.empty_text"),
                None,
            )
            .into_any_element()
        } else if rows.is_empty() {
            layout::card(
                cx,
                None,
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("holidays.no_match")),
            )
            .into_any_element()
        } else {
            let ids: Vec<HolidayId> = rows.iter().map(|row| row.holiday_id).collect();
            let total: Money = rows.iter().map(|row| row.spent).sum();
            let table_rows: Vec<Vec<AnyElement>> = rows
                .iter()
                .filter_map(|row| {
                    let holiday = snapshot.holidays.iter().find(|h| h.id == row.holiday_id)?;
                    let tone = |el: Div| {
                        if row.is_past {
                            el.text_color(cx.theme().muted_foreground)
                        } else {
                            el
                        }
                    };
                    let progress: AnyElement = match (row.budget_pct, row.budget_diff) {
                        (Some(pct), Some(diff)) => h_flex()
                            .gap_2()
                            .items_center()
                            .justify_end()
                            .child(budget_bar(cx, pct, 80.))
                            .child(div().text_xs().child(format!("{pct} %")))
                            .child(budget_diff_text(cx, diff).text_xs())
                            .into_any_element(),
                        _ => div().child("—").into_any_element(),
                    };
                    Some(vec![
                        tone(div().truncate().font_weight(FontWeight::MEDIUM))
                            .child(holiday.title.clone())
                            .into_any_element(),
                        tone(div())
                            .child(period_text(holiday, cx))
                            .into_any_element(),
                        tone(div())
                            .child(
                                rust_i18n::t!("holidays.days", count = row.duration_days)
                                    .into_owned(),
                            )
                            .into_any_element(),
                        values::money(cx, row.spent).into_any_element(),
                        match holiday.budget {
                            Some(budget) => values::money(cx, budget).into_any_element(),
                            None => div().child("—").into_any_element(),
                        },
                        progress,
                    ])
                })
                .collect();
            let table = mini_table_clickable(
                cx,
                "holiday-row",
                &[
                    flex_col(tr("holidays.title")),
                    text_col(tr("holidays.dates"), 200.),
                    num_col(tr("holidays.duration"), 70.),
                    num_col(tr("holidays.spent"), 110.),
                    num_col(tr("holidays.budget"), 110.),
                    num_col(tr("holidays.progress"), 230.),
                ],
                table_rows,
                move |index, _, cx| {
                    app_state::navigate_to(Route::HolidayDetail { id: ids[index] }, cx)
                },
            );
            layout::card(
                cx,
                None,
                v_flex().child(table).child(
                    h_flex()
                        .px_2()
                        .pt_2()
                        .gap_2()
                        .justify_between()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr("common.total"))
                        .child(values::money(cx, total)),
                ),
            )
            .into_any_element()
        };
        layout::page(
            cx,
            tr("nav.holidays"),
            new,
            v_flex().gap_4().child(filters_card).child(content),
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Form
// ---------------------------------------------------------------------------------------------

/// New stay (`existing: None`) or edit one.
pub struct HolidayForm {
    existing: Option<Holiday>,
    owner: ChoiceSelect,
    title: Entity<InputState>,
    from: Entity<DatePickerState>,
    to: Entity<DatePickerState>,
    description: Entity<TextareaState>,
    budget: Entity<InputState>,
    errors: HolidayErrors,
}

#[derive(Default)]
struct HolidayErrors {
    title: Option<SharedString>,
    from: Option<SharedString>,
    to: Option<SharedString>,
    budget: Option<SharedString>,
}

impl HolidayForm {
    pub fn open(id: Option<HolidayId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let existing = id
            .and_then(|id| snapshot.holidays.iter().find(|h| h.id == id))
            .cloned();
        let mut owners = vec![Choice::new(tr("holidays.all_owners"), None)];
        owners.extend(forms::owner_choices(&snapshot));
        let owner = forms::choice_select(
            owners,
            Some(existing.as_ref().and_then(|h| h.owner_id)),
            window,
            cx,
        );
        let title = text_input(
            existing.as_ref().map_or("", |h| h.title.as_str()),
            "",
            window,
            cx,
        );
        let from = date_input(existing.as_ref().map(|h| h.date_from), window, cx);
        let to = date_input(existing.as_ref().map(|h| h.date_to), window, cx);
        let description_text = existing
            .as_ref()
            .and_then(|h| h.description.clone())
            .unwrap_or_default();
        let description = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(description_text, window, cx);
            state
        });
        let locale = locale(cx);
        let budget = text_input(
            &existing
                .as_ref()
                .and_then(|h| h.budget)
                .map(|b| format::decimal(b.to_decimal(), 2, locale))
                .unwrap_or_default(),
            "3 000",
            window,
            cx,
        );
        let form = cx.new(|_| HolidayForm {
            existing,
            owner,
            title,
            from,
            to,
            description,
            budget,
            errors: HolidayErrors::default(),
        });
        let title = if id.is_some() {
            tr("holidays.edit")
        } else {
            tr("holidays.new")
        };
        open_sheet(title, form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut errors = HolidayErrors::default();
        let title = self.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            errors.title = Some(tr("admin.error.required"));
        }
        let from = picked_date(&self.from, cx);
        let to = picked_date(&self.to, cx);
        if from.is_none() {
            errors.from = Some(tr("admin.error.date_required"));
        }
        if to.is_none() {
            errors.to = Some(tr("admin.error.date_required"));
        }
        if let (Some(from), Some(to)) = (from, to)
            && to < from
        {
            errors.to = Some(tr("holidays.error.dates"));
        }
        let budget_text = self.budget.read(cx).value().trim().to_string();
        let budget = if budget_text.is_empty() {
            None
        } else {
            match Money::parse_user_input(&budget_text) {
                Ok(amount) if amount.is_positive() => Some(amount),
                Ok(_) => {
                    errors.budget = Some(tr("admin.error.positive"));
                    None
                }
                Err(error) => {
                    errors.budget = Some(tr(error.i18n_key()));
                    None
                }
            }
        };
        let has_errors = errors.title.is_some()
            || errors.from.is_some()
            || errors.to.is_some()
            || errors.budget.is_some();
        self.errors = errors;
        cx.notify();
        let (Some(from), Some(to)) = (from, to) else {
            return;
        };
        if has_errors {
            return;
        }
        let description = self.description.read(cx).value().trim().to_string();
        let new = NewHoliday {
            owner_id: forms::selected_value(&self.owner, cx).flatten(),
            title,
            date_from: from,
            date_to: to,
            description: (!description.is_empty()).then_some(description),
            budget,
        };
        let existing = self.existing.clone();
        let creating = existing.is_none();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match existing {
                    Some(existing) => {
                        paraige_store::holidays::update(
                            conn,
                            &Holiday {
                                id: existing.id,
                                owner_id: new.owner_id,
                                title: new.title,
                                date_from: new.date_from,
                                date_to: new.date_to,
                                description: new.description,
                                budget: new.budget,
                                created_at: existing.created_at,
                            },
                        )?;
                        Ok(existing.id)
                    }
                    None => paraige_store::holidays::insert(conn, &new),
                })
            },
            move |id, cx| {
                feedback::notify_success(cx, tr("holidays.saved"));
                if creating {
                    app_state::navigate_to(Route::HolidayDetail { id }, cx);
                }
            },
        );
        window.close_sheet(cx);
    }
}

impl Render for HolidayForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let errors = &self.errors;
        v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("holidays.owner"),
                Select::new(&self.owner),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("holidays.title"),
                Input::new(&self.title),
                errors.title.as_ref(),
            ))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("holidays.from"),
                        DatePicker::new(&self.from).placeholder(tr("transactions.pick_date")),
                        errors.from.as_ref(),
                    )))
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("holidays.to"),
                        DatePicker::new(&self.to).placeholder(tr("transactions.pick_date")),
                        errors.to.as_ref(),
                    ))),
            )
            .child(forms::form_row(
                cx,
                tr("holidays.description"),
                Textarea::new(&self.description).h(px(100.)),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("holidays.budget"),
                Input::new(&self.budget),
                errors.budget.as_ref(),
            ))
            .child(forms::form_actions(
                Button::new("save-holiday")
                    .label(tr("common.save"))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::new("cancel-holiday")
                    .label(tr("common.cancel"))
                    .ghost()
                    .on_click(|_, window, cx| window.close_sheet(cx)),
            ))
    }
}
