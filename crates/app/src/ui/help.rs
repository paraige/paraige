//! Links to the online documentation, in the language of the app.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, Div, ParentElement as _, Styled as _, div};

use crate::app_state;
use crate::i18n::tr;

/// The online documentation (RUST/31).
const DOCS_URL: &str = "https://paraige.github.io/docs/";

/// A page of the online documentation (`""` for its home), in the language of the app: the
/// site reads `?lang=`.
pub fn docs_url(page: &str, cx: &App) -> String {
    let lang = app_state::settings(cx).locale.code();
    format!("{DOCS_URL}{page}?lang={lang}")
}

/// Code of the deferred debit card note, in `Settings::help_dismissed`.
const DEFERRED_CARD: &str = "deferred_card";

/// A deferred debit card account: its monthly debit on the current account must go in a
/// "Transfer" category, or its spending counts twice. With a link to the page that explains it,
/// and "Do not show again" (`None` once closed: the page stays in the online help).
pub fn deferred_card_note(cx: &App, id: &'static str) -> Option<Div> {
    if app_state::settings(cx).is_help_dismissed(DEFERRED_CARD) {
        return None;
    }
    Some(
        v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .bg(cx.theme().info.opacity(0.12))
            .text_sm()
            .child(div().child(tr("help.deferred_card")))
            .child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .child(
                        Button::new((id, 0usize))
                            .label(tr("help.deferred_card_link"))
                            .icon(IconName::ExternalLink)
                            .ghost()
                            .xsmall()
                            .on_click(|_, _, cx| cx.open_url(&docs_url("deferred-card.html", cx))),
                    )
                    .child(
                        Button::new((id, 1usize))
                            .label(tr("help.dismiss"))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .on_click(|_, _, cx| {
                                let mut settings = app_state::settings(cx).clone();
                                settings.dismiss_help(DEFERRED_CARD);
                                app_state::save_settings(settings, cx);
                            }),
                    ),
            ),
    )
}
