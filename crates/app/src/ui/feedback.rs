//! Empty states, loading skeletons, confirmation dialogs and notifications.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::dialog::AlertDialog;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{App, Div, FontWeight, ParentElement as _, SharedString, Styled as _, Window, div};

use crate::app_state::{self, Notice};
use crate::i18n::tr;

/// Centered icon, title, explanation and an optional action button.
pub fn empty_state(
    cx: &App,
    icon: IconName,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    action: Option<Button>,
) -> Div {
    let mut block = v_flex()
        .w_full()
        .py_10()
        .gap_2()
        .items_center()
        .text_center()
        .child(
            Icon::new(icon)
                .large()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(title.into()),
        )
        .child(
            div()
                .max_w_96()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(description.into()),
        );
    if let Some(action) = action {
        block = block.child(div().pt_2().child(action));
    }
    block
}

/// Grey animated blocks shown during the very first load.
pub fn skeleton_page() -> Div {
    let tile = || Skeleton::new().h_24().flex_1().rounded_lg();
    // No padding of its own: it sits inside a page or a card, which already have one.
    v_flex()
        .gap_4()
        .child(Skeleton::new().h_8().w_64().rounded_md())
        .child(h_flex().gap_4().child(tile()).child(tile()).child(tile()))
        .child(Skeleton::new().h_64().w_full().rounded_lg())
        .child(Skeleton::new().h_40().w_full().rounded_lg())
}

/// Asks for confirmation; `on_confirm` runs only if the user confirms. Enter confirms,
/// Escape cancels. `danger` shows the confirm button in red (deletions).
pub fn confirm_dialog(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    confirm_label: impl Into<SharedString>,
    danger: bool,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let (title, message, confirm_label) = (title.into(), message.into(), confirm_label.into());
    let on_confirm = Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert: AlertDialog, _, _| {
        let alert = if danger {
            alert.ok_variant(ButtonVariant::Danger)
        } else {
            alert
        };
        let on_confirm = on_confirm.clone();
        alert
            .title(title.clone())
            .description(message.clone())
            .ok_text(confirm_label.clone())
            .cancel_text(tr("common.cancel"))
            .show_cancel(true)
            .on_ok(move |_, window, cx| {
                on_confirm(window, cx);
                true
            })
    });
}

/// Discreet confirmation ("Compte enregistré").
pub fn notify_success(cx: &mut App, message: impl Into<SharedString>) {
    app_state::push_notice(Notice::success(message), cx);
}

/// Error that stays until closed.
pub fn notify_error(cx: &mut App, message: impl Into<SharedString>) {
    app_state::push_notice(Notice::error(message), cx);
}
