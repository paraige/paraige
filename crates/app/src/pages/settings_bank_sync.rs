//! Settings › Synchronisation bancaire (RUST/27): the switch, the user's own Enable Banking
//! application (identifier and private key in the keyring or `local.json`, never in the
//! database), the redirect address, a test. The key file left on the disk can be deleted
//! (RUST/32): with it and the session, anyone can read the accounts.

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, PathPromptOptions,
    Render, SharedString, Styled as _, Window, div,
};
use paraige_store::local_config::{self, EbCredentials, SecretsPlace};

use crate::app_state::{self, AppData};
use crate::bank_sync;
use crate::i18n::tr;
use crate::ui::{feedback, layout};

pub struct BankSyncSettings {
    application_id: Entity<InputState>,
    redirect_url: Entity<InputState>,
    /// A key chosen, not saved yet: file name, content, path.
    pending_key: Option<(String, String, PathBuf)>,
    key_saved: bool,
    /// The saved key is sealed with a key of the system keyring.
    key_in_keyring: bool,
    /// The key's file, still on the disk after saving (chosen here, or downloaded from the
    /// Control Panel under the application's identifier).
    key_file: Option<PathBuf>,
    test: Option<Result<SharedString, SharedString>>,
    testing: bool,
    /// Application id read from the key's file name (Enable Banking names it after the id),
    /// put into the empty field at the next render.
    suggested_id: Option<String>,
    /// The saved return address the field was last filled with: when the setting changes
    /// elsewhere (link sheet), the field follows at the next render.
    shown_redirect: String,
    _data: gpui_kit::Subscription,
}

impl BankSyncSettings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = bank_sync::credentials();
        let app_id = saved
            .as_ref()
            .map(|c| c.application_id.clone())
            .unwrap_or_default();
        let redirect = app_state::settings(cx).eb_redirect_url.clone();
        BankSyncSettings {
            application_id: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("00000000-0000-0000-0000-000000000000")
                    .default_value(app_id)
            }),
            redirect_url: cx.new(|cx| InputState::new(window, cx).default_value(redirect.clone())),
            shown_redirect: redirect,
            pending_key: None,
            key_saved: saved.is_some(),
            key_in_keyring: key_in_keyring(),
            key_file: saved
                .as_ref()
                .and_then(|c| downloaded_key(&c.application_id)),
            test: None,
            testing: false,
            suggested_id: None,
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }

    fn choose_key(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("bank_sync.choose_key")),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = std::fs::read_to_string(&path);
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(pem) if pem.contains("PRIVATE KEY") => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let id = name.strip_suffix(".pem").unwrap_or(&name);
                        if is_application_id(id) {
                            this.suggested_id = Some(id.to_string());
                        }
                        this.pending_key = Some((name, pem, path));
                    }
                    Ok(_) => feedback::notify_error(cx, tr("bank_sync.not_a_key")),
                    Err(error) => feedback::notify_error(cx, format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Identifier and key into `local.json`, redirect address into the settings.
    fn save(&mut self, cx: &mut Context<Self>) {
        let application_id = self.application_id.read(cx).value().trim().to_string();
        let redirect = self.redirect_url.read(cx).value().trim().to_string();
        let pending = self.pending_key.as_ref().map(|(_, pem, _)| pem.clone());
        let saved = local_config::default_path().and_then(|path| {
            let mut config = local_config::load(&path)?;
            let pem = pending
                .or_else(|| {
                    config
                        .enable_banking
                        .as_ref()
                        .map(|c| c.private_key_pem.clone())
                })
                .unwrap_or_default();
            config.enable_banking =
                (!application_id.is_empty() || !pem.is_empty()).then(|| EbCredentials {
                    application_id: application_id.clone(),
                    private_key_pem: pem,
                });
            local_config::save(&path, &config)?;
            Ok(config
                .enable_banking
                .is_some_and(|c| !c.application_id.is_empty() && !c.private_key_pem.is_empty()))
        });
        match saved {
            Ok(complete) => {
                self.key_saved = complete;
                self.key_in_keyring = key_in_keyring();
                if let Some((_, _, path)) = self.pending_key.take() {
                    self.key_file = Some(path);
                }
                if redirect.starts_with("http") {
                    let mut settings = app_state::settings(cx).clone();
                    if settings.eb_redirect_url != redirect {
                        settings.eb_redirect_url = redirect;
                        app_state::save_settings(settings, cx);
                    }
                }
                feedback::notify_success(cx, tr("admin.saved"));
            }
            Err(error) => {
                log::error!("cannot save the Enable Banking application: {error:#}");
                feedback::notify_error(cx, format!("{error:#}"));
            }
        }
        cx.notify();
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        self.testing = true;
        let page = cx.entity().downgrade();
        bank_sync::test_application(cx, move |result, cx| {
            let _ = page.update(cx, |this, cx| {
                this.testing = false;
                this.test = Some(result.map(Into::into).map_err(Into::into));
                cx.notify();
            });
        });
        cx.notify();
    }
}

/// "77254934-d31d-4b28-b505-7d3f98b87639": the identifier of an Enable Banking application.
fn is_application_id(text: &str) -> bool {
    text.len() == 36
        && text.chars().enumerate().all(|(index, c)| match index {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Whether the saved secrets are in the system keyring.
fn key_in_keyring() -> bool {
    local_config::default_path()
        .and_then(|path| local_config::load(&path))
        .is_ok_and(|config| config.secrets_place() == SecretsPlace::Keyring)
}

/// `<application id>.pem` in the downloads folder: the name the Control Panel gives the key.
fn downloaded_key(application_id: &str) -> Option<PathBuf> {
    let id = application_id.trim();
    if !is_application_id(id) {
        return None;
    }
    let path = dirs::download_dir()?.join(format!("{id}.pem"));
    path.exists().then_some(path)
}

/// The key's file is still on the disk: what it allows, and a button to delete it.
fn key_file_warning(path: &Path, cx: &App) -> gpui_kit::Div {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let target = path.to_path_buf();
    v_flex()
        .gap_2()
        .p_3()
        .rounded_md()
        .bg(cx.theme().warning.opacity(0.10))
        .text_sm()
        .child(rust_i18n::t!("bank_sync.key_file_left", name = &name, folder = folder).into_owned())
        .child(
            div()
                .text_color(cx.theme().muted_foreground)
                .child(tr("bank_sync.key_file_copy")),
        )
        .child(
            h_flex().child(
                Button::new("eb-delete-key-file")
                    .label(tr("bank_sync.key_file_delete"))
                    .icon(IconName::Trash)
                    .danger()
                    .small()
                    .on_click(move |_, window, cx| {
                        let target = target.clone();
                        feedback::confirm_dialog(
                            window,
                            cx,
                            tr("bank_sync.key_file_delete"),
                            rust_i18n::t!("bank_sync.key_file_confirm", name = &name).into_owned(),
                            tr("bank_sync.key_file_delete"),
                            true,
                            move |_, cx| {
                                match std::fs::remove_file(&target) {
                                    Ok(()) => feedback::notify_success(
                                        cx,
                                        tr("bank_sync.key_file_deleted"),
                                    ),
                                    Err(error) => {
                                        log::error!("cannot delete the key file: {error}");
                                        feedback::notify_error(cx, format!("{error}"));
                                    }
                                }
                                cx.refresh_windows();
                            },
                        );
                    }),
            ),
        )
}

/// The steps to follow, from the account at Enable Banking to the first link.
fn guide(cx: &App) -> gpui_kit::Div {
    let muted = cx.theme().muted_foreground;
    let mut steps = v_flex().gap_2();
    for (index, key) in [
        "bank_sync.guide_1",
        "bank_sync.guide_2",
        "bank_sync.guide_3",
        "bank_sync.guide_4",
        "bank_sync.guide_5",
    ]
    .into_iter()
    .enumerate()
    {
        steps = steps.child(
            h_flex()
                .w_full()
                .gap_2()
                .items_start()
                .text_sm()
                .child(
                    div()
                        .w(gpui_kit::px(18.))
                        .flex_none()
                        .text_color(muted)
                        .child(format!("{}.", index + 1)),
                )
                .child(div().flex_1().min_w_0().child(tr(key))),
        );
    }
    v_flex()
        .gap_3()
        .child(layout::section_title(cx, tr("bank_sync.guide_title")))
        .child(steps)
        .child(
            h_flex().child(
                Button::new("eb-control-panel")
                    .label(tr("bank_sync.open_control_panel"))
                    .icon(IconName::ExternalLink)
                    .small()
                    .on_click(|_, _, cx| cx.open_url(bank_sync::CONTROL_PANEL_URL)),
            ),
        )
}

impl Render for BankSyncSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(id) = self.suggested_id.take()
            && self.application_id.read(cx).value().trim().is_empty()
        {
            self.application_id
                .update(cx, |input, cx| input.set_value(id, window, cx));
        }
        let settings = app_state::settings(cx).clone();
        if settings.eb_redirect_url != self.shown_redirect {
            self.shown_redirect = settings.eb_redirect_url.clone();
            let value = self.shown_redirect.clone();
            self.redirect_url
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let muted = cx.theme().muted_foreground;
        let note = |text: SharedString| div().text_sm().text_color(muted).child(text);
        let key_status: SharedString = match (&self.pending_key, self.key_saved) {
            (Some((name, _, _)), _) => rust_i18n::t!("bank_sync.key_chosen", name = name)
                .into_owned()
                .into(),
            (None, true) if self.key_in_keyring => tr("bank_sync.key_saved_keyring"),
            (None, true) => tr("bank_sync.key_saved"),
            (None, false) => tr("bank_sync.key_missing"),
        };
        let mut body = v_flex()
            .gap_4()
            .child(div().text_sm().child(tr("bank_sync.intro")))
            .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(cx.theme().warning.opacity(0.10))
                    .text_sm()
                    .child(tr("bank_sync.privacy")),
            )
            .child(
                Checkbox::new("eb-enabled")
                    .label(tr("bank_sync.enable"))
                    .checked(settings.eb_enabled)
                    .on_click(|checked: &bool, _, cx| {
                        let mut settings = app_state::settings(cx).clone();
                        settings.eb_enabled = *checked;
                        app_state::save_settings(settings, cx);
                    }),
            );
        if settings.eb_enabled {
            body = body
                .child(guide(cx))
                .child(layout::section_title(cx, tr("bank_sync.application")))
                .child(div().text_sm().child(tr("bank_sync.application_id")))
                .child(Input::new(&self.application_id))
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            Button::new("eb-choose-key")
                                .label(tr("bank_sync.choose_key"))
                                .icon(IconName::KeyRound)
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.choose_key(cx))),
                        )
                        .child(note(key_status)),
                )
                .children(
                    self.key_file
                        .as_ref()
                        .filter(|path| self.key_saved && path.exists())
                        .map(|path| key_file_warning(path, cx)),
                )
                .child(div().text_sm().child(tr("bank_sync.redirect_url")))
                .child(Input::new(&self.redirect_url))
                .child(note(tr("bank_sync.redirect_help")))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("eb-redirect-production")
                                .label(tr("bank_sync.redirect_production"))
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.redirect_url.update(cx, |input, cx| {
                                        input.set_value(
                                            bank_sync::PRODUCTION_REDIRECT_URL,
                                            window,
                                            cx,
                                        )
                                    });
                                })),
                        )
                        .child(
                            Button::new("eb-redirect-sandbox")
                                .label(tr("bank_sync.redirect_sandbox"))
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.redirect_url.update(cx, |input, cx| {
                                        input.set_value(
                                            paraige_core::settings::EB_SANDBOX_REDIRECT_URL,
                                            window,
                                            cx,
                                        )
                                    });
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("eb-save")
                                .label(tr("common.save"))
                                .primary()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                        )
                        .child(
                            Button::new("eb-test")
                                .label(tr("bank_sync.test"))
                                .small()
                                .loading(self.testing)
                                .on_click(cx.listener(|this, _, _, cx| this.test(cx))),
                        ),
                );
            if let Some(result) = &self.test {
                let (text, color) = match result {
                    Ok(text) => (text.clone(), cx.theme().success),
                    Err(text) => (text.clone(), cx.theme().danger),
                };
                body = body.child(div().text_sm().text_color(color).child(text));
            }
        }
        layout::card(cx, Some(tr("settings.tab.bank_sync")), body)
    }
}
