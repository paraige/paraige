//! Amounts, percentages, dates and badges, formatted in the current language.

use std::sync::Arc;

use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontFeatures, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div,
};
use paraige_core::model::Tx;
use paraige_core::snapshot::Snapshot;
use paraige_core::{Date, Money, format};

use crate::ui::locale;

/// Digits of equal width, so that amounts line up in columns.
pub fn tabular_numbers() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

/// A text link to another page, on the left like the text around it and no taller. A link
/// `Button` would stretch to its column and centre its label, and its height would push down
/// the fields beside it. Cut with "…" when too long.
pub fn link(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let hover = cx.theme().link_hover;
    h_flex()
        .min_w_0()
        .child(
            div()
                .id(id)
                .min_w_0()
                .truncate()
                .text_color(cx.theme().link)
                .underline()
                .cursor_pointer()
                .hover(move |style| style.text_color(hover))
                .child(label.into())
                .on_click(on_click),
        )
        .into_any_element()
}

/// "1 234,56 €", right-aligned.
pub fn money(cx: &App, amount: Money) -> Div {
    number(format::money(amount, locale(cx)), cx.theme().foreground)
}

/// An amount in another currency than the reference one: "1 234,56 $", right-aligned.
pub fn money_in(cx: &App, amount: Money, currency: &str) -> Div {
    number(
        format::money_in(amount, currency, locale(cx)),
        cx.theme().foreground,
    )
}

/// An amount in its own currency, then what it is worth in the reference currency, smaller:
/// "12 400,00 $ · 11 380,00 €". In the reference currency: the amount alone. `value` None: no
/// exchange rate ("12 400,00 $ · ?").
pub fn money_converted(
    cx: &App,
    native: Money,
    currency: &str,
    value: Option<Money>,
    signed: bool,
) -> Div {
    let locale = locale(cx);
    let text = if signed {
        format::money_signed_in(native, currency, locale)
    } else {
        format::money_in(native, currency, locale)
    };
    let color = if signed {
        sign_color(cx, native.cents().signum())
    } else {
        cx.theme().foreground
    };
    if currency == format::reference_currency() {
        return number(text, color);
    }
    let converted = value.map_or("?".to_string(), |value| format::money(value, locale));
    h_flex()
        .justify_end()
        .items_baseline()
        .gap_1()
        .child(number(text, color))
        .child(
            div()
                .text_xs()
                .whitespace_nowrap()
                .font_features(tabular_numbers())
                .text_color(cx.theme().muted_foreground)
                .child(format!("· {converted}")),
        )
}

/// A transaction's amount, signed and colored, in its currency (then converted, if foreign).
pub fn tx_amount(cx: &App, s: &Snapshot, tx: &Tx) -> Div {
    money_converted(cx, tx.amount, &tx.currency, s.tx_amount(tx), true)
}

/// Already formatted amount, colored by the sign of `amount`.
pub fn number_colored(cx: &App, text: String, amount: Money) -> Div {
    number(text, sign_color(cx, amount.cents().signum()))
}

/// Signed amount: green if > 0, red if < 0, grey if 0 ("+1 234,56 €").
pub fn money_colored(cx: &App, amount: Money) -> Div {
    number(
        format::money_signed(amount, locale(cx)),
        sign_color(cx, amount.cents().signum()),
    )
}

/// `value` compared with `reference`: green if above, grey if equal, red below.
pub fn money_vs(cx: &App, value: Money, reference: Money) -> Div {
    let color = sign_color(cx, (value.cents() - reference.cents()).signum());
    number(format::money(value, locale(cx)), color)
}

/// "12 000 € → 15 000 €": the initial value muted, the final one colored against it (a debt
/// that went down, e.g. −20 000 → −18 000, is green).
pub fn evolution(cx: &App, first: Money, last: Money) -> Div {
    h_flex()
        .justify_end()
        .gap_1()
        .child(number(
            format::money(first, locale(cx)),
            cx.theme().muted_foreground,
        ))
        .child(div().text_color(cx.theme().muted_foreground).child("→"))
        .child(money_vs(cx, last, first))
}

/// Percentage (already × 100), colored by sign; "—" when unknown.
pub fn percent_colored(cx: &App, value: Option<f64>) -> Div {
    match value {
        Some(value) => {
            let sign = if value > 0.0 { "+" } else { "" };
            let text = format!("{sign}{}", format::percent(value, 1, locale(cx)));
            number(text, sign_color(cx, value.signum() as i64))
        }
        None => number("—".to_string(), cx.theme().muted_foreground),
    }
}

/// Date in the current language ("14/03/2025").
pub fn date_text(cx: &App, date: Date) -> SharedString {
    format::date(date, locale(cx)).into()
}

/// Green, red or grey for a sign (1, -1, 0).
pub fn sign_color(cx: &App, sign: i64) -> Hsla {
    match sign {
        1.. => cx.theme().success,
        ..=-1 => cx.theme().danger,
        0 => cx.theme().muted_foreground,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    Neutral,
    Info,
    Warning,
    Danger,
    Success,
}

/// Small colored pill, e.g. "Bloqué jusqu'au 31/12/2026".
pub fn badge(text: impl Into<SharedString>, kind: BadgeKind) -> impl IntoElement {
    let tag = match kind {
        BadgeKind::Neutral => Tag::secondary(),
        BadgeKind::Info => Tag::info(),
        BadgeKind::Warning => Tag::warning(),
        BadgeKind::Danger => Tag::danger(),
        BadgeKind::Success => Tag::success(),
    };
    tag.small().child(text.into())
}

fn number(text: String, color: Hsla) -> Div {
    div()
        .text_right()
        .whitespace_nowrap()
        .font_features(tabular_numbers())
        .text_color(color)
        .child(text)
}
