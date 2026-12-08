//! Home › "Patrimoine financier": the financial part of what is owned (accounts, securities,
//! gold, silver, crypto) and the part of it available quickly: not in a blocked account, and
//! of a type counted as available (Settings › General).

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Div, FontWeight, Hsla, ParentElement as _, SharedString, Styled as _, div, px, relative,
};
use paraige_core::analytics::financial::{FinancialItem, FinancialView};
use paraige_core::analytics::valuation::BreakdownKey;
use paraige_core::ids::OwnerId;
use paraige_core::{Money, format};

use crate::i18n::tr;
use crate::ui::charts::Item;
use crate::ui::{locale, values};

/// "Détails" of the financial wealth: shown or not, and with the holders (no owner filter).
#[derive(Clone, Copy)]
pub struct Details {
    pub shown: bool,
    pub with_owners: bool,
}

/// Content of the "Patrimoine financier" tab: figures, bar, table, note. `color` gives each
/// type the color it has in the breakdown ring. `details`: the accounts and assets of each
/// type made of several, below it.
pub fn body(
    cx: &App,
    view: &FinancialView,
    color: &dyn Fn(BreakdownKey) -> Hsla,
    details: Details,
) -> Div {
    if view.rows.is_empty() {
        return v_flex()
            .py_8()
            .items_center()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(tr("common.no_data"));
    }
    v_flex()
        .gap_5()
        .child(figures(cx, view))
        .child(bar(cx, view, color))
        .child(table(cx, view, color, details))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr("home.financial_note")),
        )
}

/// Ring of the financial wealth by type.
pub fn breakdown_items(view: &FinancialView, color: &dyn Fn(BreakdownKey) -> Hsla) -> Vec<Item> {
    view.rows
        .iter()
        .map(|row| Item {
            label: tr(row.key.i18n_key()),
            value: row.value.to_f64(),
            color: color(row.key),
        })
        .collect()
}

/// "TOTAL 94 120 €" and "MOBILISABLE RAPIDEMENT 72 820 € 77 % du total".
fn figures(cx: &App, view: &FinancialView) -> Div {
    let share = format::percent(share(view.available, view.total) * 100., 0, locale(cx));
    h_flex()
        .gap_10()
        .items_end()
        .child(figure(cx, tr("home.financial_total"), view.total, None))
        .child(figure(
            cx,
            tr("home.financial_available"),
            view.available,
            Some(
                rust_i18n::t!("home.financial_share", share = share)
                    .into_owned()
                    .into(),
            ),
        ))
}

fn figure(cx: &App, label: SharedString, value: Money, detail: Option<SharedString>) -> Div {
    v_flex()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .child(label.to_uppercase()),
        )
        .child(
            h_flex()
                .gap_2()
                .items_baseline()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(values::tabular_numbers())
                        .text_color(cx.theme().foreground)
                        .child(format::money(value, locale(cx))),
                )
                .children(detail.map(|detail| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(detail)
                })),
        )
}

/// Segments narrower than this share of the bar get no name (it would not fit).
const LABEL_MIN_SHARE: f64 = 0.12;

/// One bar for the whole financial wealth, in two blocks: the available parts of every type
/// (vivid), then the parts not available (pale), each block titled above with its total.
/// Types are named inside their segment when it is wide enough.
fn bar(cx: &App, view: &FinancialView, color: &dyn Fn(BreakdownKey) -> Hsla) -> Div {
    let unavailable_total = view.total - view.available;
    let segment = |value: Money, label: SharedString, bg: Hsla, text_color: Hsla| {
        let width = share(value, view.total);
        h_flex()
            .w(relative(width as f32))
            .h_full()
            .items_center()
            .bg(bg)
            .children((width >= LABEL_MIN_SHARE).then(|| {
                div()
                    .px_1p5()
                    .min_w_0()
                    .truncate()
                    .text_color(text_color)
                    .child(label)
            }))
    };
    let mut track = h_flex()
        .w_full()
        .h(px(30.))
        .gap(px(2.))
        .rounded_md()
        .overflow_hidden()
        .text_xs()
        .font_weight(FontWeight::MEDIUM);
    for row in view.rows.iter().filter(|row| row.available.is_positive()) {
        track = track.child(segment(
            row.available,
            tr(row.key.i18n_key()),
            color(row.key),
            gpui_kit::white(),
        ));
    }
    if unavailable_total.is_positive() {
        // A wider gap between the two blocks.
        track = track.child(div().w(px(4.)).flex_none());
        for row in &view.rows {
            let unavailable = row.value - row.available;
            if unavailable.is_positive() {
                track = track.child(segment(
                    unavailable,
                    tr(row.key.i18n_key()),
                    color(row.key).opacity(0.3),
                    cx.theme().foreground.opacity(0.8),
                ));
            }
        }
    }
    let muted = cx.theme().muted_foreground;
    let caption = |title: SharedString, part: Money| {
        format!(
            "{title} · {}",
            format::money_compact(part.to_f64(), locale(cx))
        )
    };
    // The available block titled from the bar's start, the other one up to its end: a narrow
    // block keeps its whole title (it reaches over the other block's side if needed).
    let mut captions = h_flex()
        .w_full()
        .gap_4()
        .justify_between()
        .text_xs()
        .text_color(muted);
    if view.available.is_positive() {
        captions = captions.child(
            div()
                .min_w_0()
                .truncate()
                .border_l_2()
                .border_color(cx.theme().border)
                .pl_1p5()
                .child(caption(tr("home.financial_available"), view.available)),
        );
    }
    if unavailable_total.is_positive() {
        captions = captions.child(
            div()
                .flex_none()
                .ml_auto()
                .border_r_2()
                .border_color(cx.theme().border)
                .pr_1p5()
                .child(caption(
                    tr("home.financial_not_available_title"),
                    unavailable_total,
                )),
        );
    }
    v_flex().gap_1().child(captions).child(track)
}

/// Type, value, available quickly, share of the total.
fn table(
    cx: &App,
    view: &FinancialView,
    color: &dyn Fn(BreakdownKey) -> Hsla,
    details: Details,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let header = h_flex()
        .px_2()
        .pb_1()
        .gap_4()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .child(
            div()
                .flex_1()
                .child(tr("home.financial_type").to_uppercase()),
        )
        .child(
            div()
                .w_32()
                .text_right()
                .child(tr("home.financial_value").to_uppercase()),
        )
        .child(
            div()
                .w_32()
                .text_right()
                .child(tr("home.financial_available_short").to_uppercase()),
        )
        .child(div().w_12().text_right().child("%"));
    let mut table = v_flex().gap_0p5().child(header);
    for row in &view.rows {
        // "bloqué jusqu'au" only when every account of the type is; otherwise the blocked ones
        // are told in the details.
        let all_blocked = row.items.iter().all(|item| item.blocked_until.is_some());
        let note: Option<SharedString> = match row.blocked_until {
            Some(_) if !all_blocked && details.shown => Some(tr("home.financial_partly")),
            Some(_) if !all_blocked => Some(tr("home.financial_partly_blocked")),
            Some(until) => Some(
                rust_i18n::t!(
                    "home.financial_blocked_until",
                    date = format::date(until, locale(cx))
                )
                .into_owned()
                .into(),
            ),
            None if row.excluded => Some(tr("home.financial_excluded")),
            None => None,
        };
        let label = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .child(
                div()
                    .size(px(10.))
                    .rounded_sm()
                    .flex_none()
                    .bg(color(row.key)),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .text_color(cx.theme().foreground)
                            .child(tr(row.key.i18n_key())),
                    )
                    .children(
                        note.map(|note| div().text_xs().text_color(muted).truncate().child(note)),
                    ),
            );
        let available_cell = available_cell(cx, row.value, row.available);
        table = table.child(
            h_flex()
                .px_2()
                .py_1p5()
                .gap_4()
                .text_sm()
                .child(label)
                .child(values::money(cx, row.value).w_32())
                .child(available_cell.w_32())
                .child(
                    div()
                        .w_12()
                        .text_right()
                        .font_features(values::tabular_numbers())
                        .text_color(muted)
                        .child(format::percent(
                            share(row.value, view.total) * 100.,
                            0,
                            locale(cx),
                        )),
                ),
        );
        if details.shown && row.items.len() > 1 {
            for item in &row.items {
                table = table.child(detail_line(cx, item, details.with_owners));
            }
        }
    }
    table.child(
        h_flex()
            .mt_1()
            .px_2()
            .py_2()
            .gap_4()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground)
            .child(div().flex_1().child(tr("home.financial_total")))
            .child(values::money(cx, view.total).w_32())
            .child(values::money(cx, view.available).w_32())
            .child(div().w_12()),
    )
}

/// The available part: plain when it is the whole value, "—" when none of it, pale otherwise.
fn available_cell(cx: &App, value: Money, available: Money) -> Div {
    let muted = cx.theme().muted_foreground;
    if available == value {
        values::money(cx, available)
    } else if available.is_zero() {
        div().text_right().text_color(muted).child("—")
    } else {
        values::money(cx, available).text_color(muted)
    }
}

/// One account or asset below its type ("Détails"): indented, smaller, muted.
fn detail_line(cx: &App, item: &FinancialItem, with_owners: bool) -> Div {
    let muted = cx.theme().muted_foreground;
    let blocked = item
        .blocked_until
        .map(|until| format::date(until, locale(cx)));
    h_flex()
        .pl_8()
        .pr_2()
        .py_1()
        .gap_4()
        .text_xs()
        .text_color(muted)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(div().flex_none().child(item.name.clone()))
                .children(with_owners.then(|| {
                    div()
                        .flex_none()
                        .child(format!("· {}", owner_names(cx, &item.owners)))
                }))
                .children(blocked.map(|date| {
                    // A lock and the end date: "bloqué jusqu'au" is on the type's line.
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .items_center()
                        .child(Icon::new(IconName::Lock).xsmall())
                        .child(date)
                })),
        )
        .child(values::money(cx, item.value).w_32().text_color(muted))
        .child(
            available_cell(cx, item.value, item.available)
                .w_32()
                .text_color(muted),
        )
        .child(div().w_12())
}

/// "Alex", "Alex & Eva".
fn owner_names(cx: &App, owners: &[OwnerId]) -> String {
    let snapshot = &crate::app_state::data(cx).snapshot;
    owners
        .iter()
        .map(|id| {
            snapshot
                .owner(*id)
                .map_or_else(|| format!("#{id}"), |owner| owner.display_name.clone())
        })
        .collect::<Vec<_>>()
        .join(" & ")
}

/// `part / whole`, 0 when the whole is zero.
fn share(part: Money, whole: Money) -> f64 {
    if whole.is_zero() {
        0.
    } else {
        part.to_f64() / whole.to_f64()
    }
}
