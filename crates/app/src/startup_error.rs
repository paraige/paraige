//! Minimal window shown when the database cannot be opened (instead of crashing).

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    Context, FontWeight, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div,
};

use crate::i18n::tr;

pub struct StartupError {
    pub path: SharedString,
    pub message: SharedString,
}

impl Render for StartupError {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_8()
            .gap_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(tr("startup.db_error")),
            )
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.path.clone()),
            )
            .child(
                div()
                    .text_color(cx.theme().danger)
                    .child(self.message.clone()),
            )
    }
}
