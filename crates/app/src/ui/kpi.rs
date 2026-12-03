//! Key figures ("Patrimoine net 412 350 €").

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{App, Div, FontWeight, ParentElement as _, SharedString, Styled as _, div};
use paraige_core::{Money, format};

use crate::ui::{locale, values};

/// A row of tiles, all as tall as the tallest one; wraps on a narrow window.
pub fn kpi_row(tiles: impl IntoIterator<Item = Div>) -> Div {
    h_flex().flex_wrap().gap_4().items_stretch().children(tiles)
}

/// The main figure of a page (e.g. net worth): like `kpi_tile`, larger and highlighted.
pub fn hero_tile(
    cx: &App,
    label: impl Into<SharedString>,
    value: Money,
    delta: Option<Money>,
) -> Div {
    kpi_tile(cx, label, value, delta)
        .border_color(cx.theme().primary)
        .min_w_64()
}

/// Label in small capitals, big value, optional signed and colored change below.
pub fn kpi_tile(
    cx: &App,
    label: impl Into<SharedString>,
    value: Money,
    delta: Option<Money>,
) -> Div {
    let mut tile = v_flex()
        .gap_1()
        .p_4()
        .min_w_48()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .child(label.into().to_uppercase()),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(values::tabular_numbers())
                .text_color(cx.theme().foreground)
                .child(format::money(value, locale(cx))),
        );
    if let Some(delta) = delta {
        tile = tile.child(values::money_colored(cx, delta).text_left().text_sm());
    }
    tile
}
