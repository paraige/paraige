//! Settings › Données › Clés secrètes (RUST/32): where the API keys and the Enable Banking key
//! are kept (sealed with a key of the system keyring, or in clear in `local.json`), and the
//! choice between the two.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, Div, FontWeight, ParentElement as _, SharedString, Styled as _, div};
use paraige_store::local_config::{self, SecretsPlace, Unreadable};

use crate::i18n::tr;
use crate::ui::{feedback, layout};

/// The "Clés secrètes" card.
pub fn secrets_card(cx: &App) -> Div {
    let keyring = local_config::system_keyring().is_some();
    let config = local_config::default_path()
        .and_then(|path| local_config::load(&path))
        .unwrap_or_default();
    let place = config.secrets_place();
    let in_file = config.secrets_in_file;
    let (icon, safe, status): (IconName, bool, SharedString) = match &place {
        SecretsPlace::Keyring => (IconName::Lock, true, tr("secrets.status_keyring")),
        SecretsPlace::File if in_file => (IconName::LockOpen, false, tr("secrets.status_file")),
        SecretsPlace::File if keyring => {
            (IconName::LockOpen, false, tr("secrets.status_file_pending"))
        }
        SecretsPlace::File => (
            IconName::LockOpen,
            false,
            tr("secrets.status_file_no_keyring"),
        ),
        SecretsPlace::Nowhere if keyring && !in_file => {
            (IconName::Lock, true, tr("secrets.status_none_keyring"))
        }
        SecretsPlace::Nowhere => (IconName::LockOpen, false, tr("secrets.status_none_file")),
        SecretsPlace::Unreadable(why) => (
            IconName::TriangleAlert,
            false,
            rust_i18n::t!("secrets.status_unreadable", reason = reason(why))
                .into_owned()
                .into(),
        ),
    };
    let unreadable = matches!(place, SecretsPlace::Unreadable(_));
    let mut body = v_flex()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .items_start()
                .child(Icon::new(icon).mt_0p5().text_color(if unreadable {
                    cx.theme().danger
                } else if safe {
                    cx.theme().success
                } else {
                    cx.theme().muted_foreground
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::MEDIUM)
                        .child(status),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("secrets.what")),
        )
        .child(
            Checkbox::new("secrets-keyring")
                .label(tr("secrets.use_keyring"))
                .checked(keyring && !in_file)
                .disabled(!keyring || unreadable)
                .on_click(|checked: &bool, _, cx| set_in_file(!*checked, cx)),
        );
    // Secrets left in clear although the keyring is wanted (it refused at start): retry.
    if place == SecretsPlace::File && keyring && !in_file {
        body = body.child(
            h_flex().child(
                Button::new("secrets-move")
                    .label(tr("secrets.move_now"))
                    .icon(IconName::Lock)
                    .primary()
                    .small()
                    .on_click(|_, _, cx| set_in_file(false, cx)),
            ),
        );
    }
    layout::card(
        cx,
        Some(tr("secrets.title")),
        body.child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr(if keyring {
                    "secrets.help"
                } else {
                    "secrets.help_no_keyring"
                })),
        ),
    )
}

fn reason(why: &Unreadable) -> String {
    match why {
        Unreadable::NoKeyring => tr("secrets.reason_no_keyring").to_string(),
        Unreadable::KeyMissing => tr("secrets.reason_key_missing").to_string(),
        Unreadable::Refused(error) => {
            rust_i18n::t!("secrets.reason_refused", error = error).into_owned()
        }
        Unreadable::Damaged => tr("secrets.reason_damaged").to_string(),
    }
}

/// Keeps the secrets in clear in `local.json` (`true`) or in the keyring, and writes the file
/// again accordingly.
fn set_in_file(in_file: bool, cx: &mut App) {
    let saved = local_config::default_path().and_then(|path| {
        let mut config = local_config::load(&path)?;
        config.secrets_in_file = in_file;
        local_config::save(&path, &config)?;
        Ok(local_config::load(&path)?.secrets_place())
    });
    match saved {
        Ok(SecretsPlace::Keyring) => feedback::notify_success(cx, tr("secrets.now_keyring")),
        Ok(_) if in_file => feedback::notify_success(cx, tr("secrets.now_file")),
        Ok(_) => feedback::notify_success(cx, tr("admin.saved")),
        Err(error) => {
            log::error!("cannot change where the secrets are kept: {error:#}");
            feedback::notify_error(cx, format!("{error:#}"));
        }
    }
    cx.refresh_windows();
}
