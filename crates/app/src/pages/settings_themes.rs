//! Settings › Apparence: one tile per theme, with a small preview of its colours.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Div, ElementId, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use paraige_core::settings::ThemePreference;

use crate::app_state;
use crate::i18n::tr;
use crate::themes::{self, Preview};

const TILE_WIDTH: f32 = 170.;
const PREVIEW_HEIGHT: f32 = 84.;

fn half(content: Div) -> Div {
    div()
        .w_1_2()
        .h_full()
        .overflow_hidden()
        .flex()
        .child(content)
}

/// A miniature window: sidebar, two lines of text, a primary button, a gain and a loss.
fn miniature(preview: Preview) -> Div {
    let line = |width: f32| {
        div()
            .h(px(5.))
            .w(px(width))
            .rounded_full()
            .bg(preview.foreground.opacity(0.75))
    };
    let muted = |width: f32| {
        div()
            .h(px(4.))
            .w(px(width))
            .rounded_full()
            .bg(preview.muted)
    };
    let dot = |color| div().size(px(8.)).rounded_full().bg(color);
    h_flex()
        .flex_1()
        .h_full()
        .child(
            v_flex()
                .w(px(30.))
                .h_full()
                .gap_1()
                .p_1p5()
                .bg(preview.sidebar)
                .child(
                    div()
                        .h(px(4.))
                        .w(px(16.))
                        .rounded_full()
                        .bg(preview.primary),
                )
                .child(muted(14.))
                .child(muted(18.)),
        )
        .child(
            v_flex()
                .flex_1()
                .h_full()
                .gap_1p5()
                .p_2()
                .bg(preview.background)
                .child(line(60.))
                .child(muted(80.))
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().h(px(10.)).w(px(28.)).rounded_sm().bg(preview.primary))
                        .child(
                            div()
                                .h(px(10.))
                                .w(px(18.))
                                .rounded_sm()
                                .bg(preview.secondary.opacity(0.6)),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(dot(preview.success))
                        .child(dot(preview.danger)),
                ),
        )
}

fn tile(
    preference: ThemePreference,
    current: ThemePreference,
    cx: &App,
) -> impl gpui_kit::IntoElement {
    let selected = preference == current;
    let picture = if preference == ThemePreference::System {
        // Half light, half dark.
        h_flex()
            .size_full()
            .child(half(miniature(themes::preview(preference, false, cx))))
            .child(half(miniature(themes::preview(preference, true, cx))))
    } else {
        h_flex()
            .size_full()
            .child(miniature(themes::preview(preference, false, cx)))
    };
    let border = if selected {
        cx.theme().primary
    } else {
        cx.theme().border
    };
    let mut label = h_flex()
        .gap_1()
        .items_center()
        .text_sm()
        .child(tr(preference.i18n_key()));
    if selected {
        label = label.font_weight(FontWeight::SEMIBOLD).child(
            Icon::new(IconName::Check)
                .small()
                .text_color(cx.theme().primary),
        );
    }
    let hover = cx.theme().primary.opacity(0.6);
    v_flex()
        .id(ElementId::Name(
            format!("theme-{}", preference.code()).into(),
        ))
        .w(px(TILE_WIDTH))
        .gap_1p5()
        .cursor_pointer()
        .child(
            div()
                .h(px(PREVIEW_HEIGHT))
                .w_full()
                .rounded_md()
                .overflow_hidden()
                .border_2()
                .border_color(border)
                .hover(move |style| style.border_color(hover))
                .child(picture),
        )
        .child(label)
        .on_click(move |_, _, cx| app_state::set_theme(preference, cx))
}

/// Every theme, as tiles.
pub fn theme_picker(cx: &App, current: ThemePreference) -> Div {
    let mut row = h_flex().flex_wrap().gap_4();
    for preference in ThemePreference::ALL {
        row = row.child(tile(preference, current, cx));
    }
    v_flex().gap_3().child(row).child(
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr("settings.themes_help")),
    )
}
