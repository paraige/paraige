//! Filters shown above the content: owner, year, period, month.
//!
//! Each filter takes the current value and a callback called with the new value. In a page:
//! `owner_filter(cx, self.owner, cx.listener(|this, owner, _, cx| { this.owner = *owner; … }))`.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, Div, ElementId, Entity, FontWeight, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div,
};
use paraige_core::YearMonth;
use paraige_core::chart_data::PeriodRange;
use paraige_core::format;
use paraige_core::ownership::Holder;
use paraige_core::settings::Settings;
use paraige_core::snapshot::Snapshot;

use crate::app_state;
use crate::i18n::tr;
use crate::ui::locale;

/// Callback of a filter, called with the newly chosen value.
pub type OnChange<K> = Rc<dyn Fn(&K, &mut Window, &mut App)>;

/// A row of toggle buttons, one per `(key, label)`; the selected one is highlighted.
/// The row wraps when there are many choices.
pub fn segmented<K: Clone + PartialEq + 'static>(
    id: impl Into<SharedString>,
    choices: Vec<(K, SharedString)>,
    selected: K,
    on_change: impl Fn(&K, &mut Window, &mut App) + 'static,
) -> Div {
    let id = id.into();
    let on_change: OnChange<K> = Rc::new(on_change);
    let mut row = h_flex().flex_wrap().gap_1();
    for (index, (key, label)) in choices.into_iter().enumerate() {
        let is_selected = key == selected;
        let on_change = on_change.clone();
        let mut button = Button::new(ElementId::NamedInteger(id.clone(), index as u64))
            .label(label)
            .small()
            .selected(is_selected)
            .on_click(move |_, window, cx| on_change(&key, window, cx));
        button = if is_selected {
            button.primary()
        } else {
            button.ghost()
        };
        row = row.child(button);
    }
    row
}

/// The choices of the owner filter besides "Tous", as set in Admin › Owners: the owners (by
/// name), then the groups that have members. Empty with a single owner: everything is theirs.
pub fn holder_choices(snapshot: &Snapshot, settings: &Settings) -> Vec<(Holder, SharedString)> {
    if snapshot.owners.len() <= 1 {
        return Vec::new();
    }
    let shows = settings.owner_filter_shows;
    let mut choices = Vec::new();
    if shows.owners() {
        choices.extend(
            snapshot
                .owners
                .iter()
                .map(|owner| (Holder::Owner(owner.id), owner.display_name.clone().into())),
        );
    }
    if shows.groups() {
        choices.extend(
            snapshot
                .owner_groups
                .iter()
                .filter(|group| !group.members.is_empty())
                .map(|group| (Holder::Group(group.id), group.name.clone().into())),
        );
    }
    choices
}

/// "Détenteur : Tous | Alex | Eva | Couple…". Hidden when there is nothing to choose (a single
/// owner, or nothing offered besides "Tous").
pub fn owner_filter(
    cx: &App,
    selected: Option<Holder>,
    on_change: impl Fn(&Option<Holder>, &mut Window, &mut App) + 'static,
) -> Div {
    let snapshot = &app_state::data(cx).snapshot;
    let mut holders = holder_choices(snapshot, app_state::settings(cx));
    if holders.is_empty() {
        return div();
    }
    // A choice no longer offered (the default filter, before the settings changed) stays
    // visible while selected.
    if let Some(holder) = selected
        && !holders.iter().any(|(candidate, _)| *candidate == holder)
        && let Some(name) = snapshot.holder_name(holder)
    {
        holders.push((holder, name.to_string().into()));
    }
    let mut choices = vec![(None, tr("common.all"))];
    choices.extend(
        holders
            .into_iter()
            .map(|(holder, name)| (Some(holder), name)),
    );
    labelled(
        cx,
        tr("common.owner_filter"),
        segmented("owner-filter", choices, selected, on_change),
    )
}

/// The owner filter's choice when a page opens (Admin › Owners › default filter), if it still
/// exists; otherwise "Tous".
pub fn default_holder(cx: &App) -> Option<Holder> {
    let snapshot = &app_state::data(cx).snapshot;
    app_state::settings(cx)
        .default_holder
        .filter(|holder| snapshot.owners.len() > 1 && snapshot.holder_name(*holder).is_some())
}

/// "Tous" + the given years (most recent first).
pub fn year_filter(
    years: &[i16],
    selected: Option<i16>,
    on_change: impl Fn(&Option<i16>, &mut Window, &mut App) + 'static,
) -> Div {
    let mut choices = vec![(None, tr("common.all"))];
    choices.extend(
        years
            .iter()
            .map(|&year| (Some(year), SharedString::from(year.to_string()))),
    );
    segmented("year-filter", choices, selected, on_change)
}

/// "[Tous] ‹ 2025 ›": the whole period, or one of `years` (with data) chosen with the arrows.
/// Compact whatever the number of years. `shown` is the year displayed while "Tous" is chosen.
pub fn year_nav(
    years: &[i16],
    selected: Option<i16>,
    shown: i16,
    on_change: impl Fn(&Option<i16>, &mut Window, &mut App) + 'static,
) -> Div {
    let on_change: OnChange<Option<i16>> = Rc::new(on_change);
    let year = selected.unwrap_or(shown);
    let previous = years
        .iter()
        .rev()
        .find(|candidate| **candidate < year)
        .copied();
    let next = years.iter().find(|candidate| **candidate > year).copied();
    let button = |id: &'static str, target: Option<i16>| {
        let on_change = on_change.clone();
        Button::new(id)
            .ghost()
            .small()
            .on_click(move |_, window, cx| on_change(&target, window, cx))
    };
    let all = button("year-all", None)
        .label(tr("common.all"))
        .selected(selected.is_none());
    let current = button("year-current", Some(year))
        .label(year.to_string())
        .selected(selected.is_some());
    let (all, current) = if selected.is_none() {
        (all.primary(), current)
    } else {
        (all, current.primary())
    };
    h_flex()
        .gap_1()
        .child(all)
        .child(
            button("year-prev", previous)
                .icon(IconName::ChevronLeft)
                .disabled(previous.is_none()),
        )
        .child(current)
        .child(
            button("year-next", next)
                .icon(IconName::ChevronRight)
                .disabled(next.is_none()),
        )
}

/// "1 an | 3 ans | 5 ans | Tout".
pub fn period_range(
    selected: PeriodRange,
    on_change: impl Fn(&PeriodRange, &mut Window, &mut App) + 'static,
) -> Div {
    let choices = PeriodRange::ALL
        .into_iter()
        .map(|range| (range, tr(range.i18n_key())))
        .collect();
    segmented("period-range", choices, selected, on_change)
}

/// "‹  mars 2025  ›  [Aujourd'hui]". Clicking the month opens a grid of the 12 months with
/// year arrows.
pub fn month_nav(
    cx: &App,
    month: YearMonth,
    on_change: impl Fn(&YearMonth, &mut Window, &mut App) + 'static,
) -> Div {
    let on_change: OnChange<YearMonth> = Rc::new(on_change);
    let label = format::month_label(month, locale(cx));
    let arrow =
        |id: &'static str, icon: IconName, target: YearMonth, on_change: &OnChange<YearMonth>| {
            let on_change = on_change.clone();
            Button::new(id)
                .icon(icon)
                .ghost()
                .small()
                .on_click(move |_, window, cx| on_change(&target, window, cx))
        };
    let previous = arrow(
        "month-prev",
        IconName::ChevronLeft,
        month.prev(),
        &on_change,
    );
    let next = arrow(
        "month-next",
        IconName::ChevronRight,
        month.next(),
        &on_change,
    );
    let today = YearMonth::current();
    let on_today = on_change.clone();

    h_flex()
        .gap_1()
        .child(previous)
        .child(
            Popover::new("month-picker")
                .trigger(Button::new("month-label").label(label).ghost().small())
                .content(move |_, window, cx| {
                    month_grid(month, on_change.clone(), cx.entity(), window, cx)
                }),
        )
        .child(next)
        .child(
            Button::new("month-today")
                .label(tr("common.today"))
                .small()
                .ghost()
                .disabled(month == today)
                .on_click(move |_, window, cx| on_today(&today, window, cx)),
        )
}

/// Popover content: "‹ 2025 ›" then the 12 months; a click chooses and closes.
fn month_grid(
    current: YearMonth,
    on_change: OnChange<YearMonth>,
    popover: Entity<PopoverState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // Year shown in the grid, changed by the arrows without choosing a month. Keyed by the
    // current month, so that it starts again from the current year after each choice.
    let month_index = (current.year as u64) * 12 + current.month as u64;
    let key = ElementId::NamedInteger("month-grid-year".into(), month_index);
    let shown_year = window.use_keyed_state(key, cx, |_, _| current.year);
    let year = *shown_year.read(cx);
    let year_arrow = |id: &'static str, icon: IconName, delta: i16| {
        let shown_year = shown_year.clone();
        Button::new(id)
            .icon(icon)
            .ghost()
            .xsmall()
            .on_click(move |_, _, cx| {
                shown_year.update(cx, |year, cx| {
                    *year += delta;
                    cx.notify();
                });
            })
    };

    let mut grid = div().grid().grid_cols(3).gap_1();
    for month in 1..=12 {
        let target = YearMonth::new(year, month);
        let on_change = on_change.clone();
        let popover = popover.clone();
        let mut button = Button::new(("month", month as u64))
            .label(format::month_short(month, locale(cx)))
            .small()
            .on_click(move |_, window, cx| {
                popover.update(cx, |state, cx| state.dismiss(window, cx));
                on_change(&target, window, cx);
            });
        button = if target == current {
            button.primary()
        } else {
            button.ghost()
        };
        grid = grid.child(button);
    }

    v_flex()
        .p_2()
        .gap_2()
        .w_56()
        .child(
            h_flex()
                .justify_between()
                .child(year_arrow("year-prev", IconName::ChevronLeft, -1))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().foreground)
                        .child(year.to_string()),
                )
                .child(year_arrow("year-next", IconName::ChevronRight, 1)),
        )
        .child(grid)
        .into_any_element()
}

/// "Détenteur :" in grey before a filter.
fn labelled(cx: &App, label: SharedString, filter: impl IntoElement) -> Div {
    h_flex()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(filter)
}
