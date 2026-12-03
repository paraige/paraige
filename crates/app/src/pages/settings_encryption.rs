//! Settings › Données › Chiffrement (RUST/30-chiffrement-base.md): encrypt the database, choose
//! how its key is protected (this computer's keyring, or a password at each start), show the
//! recovery key, decrypt. Encrypting and decrypting rewrite the file: they are prepared here and
//! applied when Paraige restarts, before the database is opened.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, FontWeight, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use paraige_store::encryption::{
    self, DataKey, EncryptionRequest, KeyFile, Mode, SystemKeyStore, UnsealError,
};

use crate::app_state::{self, Notice};
use crate::i18n::tr;
use crate::pages::admin_forms::{note, open_sheet};
use crate::ui::{filters, forms, layout};

/// Minimum length of a password.
const MIN_PASSWORD: usize = 8;

/// How the database is protected now.
pub(super) fn current_mode(cx: &App) -> Option<Mode> {
    let db = &app_state::data(cx).db;
    db.key()?;
    KeyFile::read(&encryption::key_file_path(db.path()))
        .ok()
        .flatten()
        .map(|file| file.mode)
}

/// The "Chiffrement" card.
pub fn encryption_card(cx: &App) -> Div {
    let mode = current_mode(cx);
    let (icon, status) = match mode {
        None => (IconName::LockOpen, tr("encryption.status_plain")),
        Some(Mode::Keyring) => (IconName::Lock, tr("encryption.status_keyring")),
        Some(Mode::Password) => (IconName::Lock, tr("encryption.status_password")),
    };
    let button = |id: &'static str, label: &str, action: Action| {
        Button::new(id)
            .label(tr(label))
            .small()
            .on_click(move |_, window, cx| EncryptionForm::open(action, window, cx))
    };
    let mut actions = h_flex().gap_2().flex_wrap();
    actions = match mode {
        None => actions.child(
            button("enc-encrypt", "encryption.encrypt", Action::Encrypt)
                .primary()
                .icon(IconName::Lock),
        ),
        Some(mode) => {
            let actions = match mode {
                Mode::Keyring => actions.child(button(
                    "enc-use-password",
                    "encryption.use_password",
                    Action::UsePassword,
                )),
                Mode::Password => actions
                    .child(
                        Button::new("enc-lock")
                            .label(tr("encryption.lock"))
                            .icon(IconName::Lock)
                            .small()
                            .on_click(|_, _, cx| crate::restart(cx)),
                    )
                    .child(button(
                        "enc-change-password",
                        "encryption.change_password",
                        Action::ChangePassword,
                    ))
                    .child(button(
                        "enc-use-keyring",
                        "encryption.use_keyring",
                        Action::UseKeyring,
                    )),
            };
            actions
                .child(
                    button(
                        "enc-recovery",
                        "encryption.show_recovery",
                        Action::ShowRecovery,
                    )
                    .icon(IconName::KeyRound),
                )
                .child(button("enc-decrypt", "encryption.decrypt", Action::Decrypt).ghost())
        }
    };
    let help = match mode {
        None => tr("encryption.help_plain"),
        Some(Mode::Keyring) => tr("encryption.help_keyring"),
        Some(Mode::Password) => tr("encryption.help_password"),
    };
    layout::card(
        cx,
        Some(tr("encryption.title")),
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(icon).text_color(if mode.is_some() {
                        cx.theme().success
                    } else {
                        cx.theme().muted_foreground
                    }))
                    .child(div().font_weight(FontWeight::MEDIUM).child(status)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(help),
            )
            .child(actions)
            .child(note(cx, tr("encryption.disk_hint"), false)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Encrypt,
    ChangePassword,
    UsePassword,
    UseKeyring,
    ShowRecovery,
    Decrypt,
}

impl Action {
    /// The button's label, without its "…".
    fn title(self) -> SharedString {
        let label = tr(match self {
            Action::Encrypt => "encryption.encrypt",
            Action::ChangePassword => "encryption.change_password",
            Action::UsePassword => "encryption.use_password",
            Action::UseKeyring => "encryption.use_keyring",
            Action::ShowRecovery => "encryption.show_recovery",
            Action::Decrypt => "encryption.decrypt",
        });
        SharedString::from(label.trim_end_matches('…').to_string())
    }

    /// A new password is typed (twice).
    fn sets_password(self, mode: Mode) -> bool {
        match self {
            Action::Encrypt => mode == Mode::Password,
            Action::ChangePassword | Action::UsePassword => true,
            _ => false,
        }
    }
}

/// The panel of one action.
struct EncryptionForm {
    action: Action,
    /// Password mode now: the current password is asked first (except to encrypt).
    asks_current: bool,
    /// Encrypt: keyring or password.
    mode: Mode,
    keyring_available: bool,
    current: Entity<InputState>,
    new_password: Entity<InputState>,
    confirm: Entity<InputState>,
    encrypt_backups: bool,
    /// Encrypt, second step: the new key, shown as the recovery key.
    new_key: Option<DataKey>,
    noted: bool,
    /// Show the recovery key: once the password is checked.
    revealed: Option<SharedString>,
    error: Option<SharedString>,
    busy: bool,
}

impl EncryptionForm {
    fn open(action: Action, window: &mut Window, cx: &mut App) {
        let keyring_available = SystemKeyStore::available();
        let asks_current = action != Action::Encrypt && current_mode(cx) == Some(Mode::Password);
        let masked = |placeholder: &str, window: &mut Window, cx: &mut App| {
            let placeholder = tr(placeholder);
            cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(placeholder)
            })
        };
        let current = masked("encryption.current_password", window, cx);
        let new_password = masked("encryption.new_password", window, cx);
        let confirm = masked("encryption.confirm_password", window, cx);
        // Nothing to type to see the recovery key when the database opens by itself.
        let revealed = (action == Action::ShowRecovery && !asks_current)
            .then(|| app_state::data(cx).db.key().map(recovery_text))
            .flatten();
        let form = cx.new(|_| EncryptionForm {
            action,
            asks_current,
            mode: if keyring_available {
                Mode::Keyring
            } else {
                Mode::Password
            },
            keyring_available,
            current,
            new_password,
            confirm,
            encrypt_backups: true,
            new_key: None,
            noted: false,
            revealed,
            error: None,
            busy: false,
        });
        open_sheet(action.title(), form, window, cx);
    }

    /// The typed new password, when both fields agree and it is long enough.
    fn checked_new_password(&mut self, cx: &App) -> Option<String> {
        let typed = self.new_password.read(cx).value().to_string();
        let again = self.confirm.read(cx).value().to_string();
        self.error = if typed.chars().count() < MIN_PASSWORD {
            Some(rust_i18n::t!("encryption.error.too_short", n = MIN_PASSWORD).into())
        } else if typed != again {
            Some(tr("encryption.error.mismatch"))
        } else {
            None
        };
        self.error.is_none().then_some(typed)
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        let new_password = if self.action.sets_password(self.mode) {
            match self.checked_new_password(cx) {
                Some(password) => Some(password),
                None => return cx.notify(),
            }
        } else {
            None
        };
        // Encrypt, first step: a new key, shown as the recovery key before anything is done.
        if self.action == Action::Encrypt && self.new_key.is_none() {
            match DataKey::generate() {
                Ok(key) => self.new_key = Some(key),
                Err(error) => self.error = Some(format!("{error:#}").into()),
            }
            return cx.notify();
        }
        let current = self
            .asks_current
            .then(|| self.current.read(cx).value().to_string());
        let db = app_state::data(cx).db.clone();
        let Some(key) = self.new_key.clone().or_else(|| db.key().cloned()) else {
            return;
        };
        let (action, mode, encrypt_backups) = (self.action, self.mode, self.encrypt_backups);
        self.busy = true;
        cx.notify();
        // Argon2 and the copies of the database take time: off the UI thread.
        let task = cx.background_executor().spawn(async move {
            let path = db.path().to_path_buf();
            if let Some(typed) = current {
                check_password(&path, &key, &typed)?;
            }
            let store = SystemKeyStore;
            let error = |error: anyhow::Error| SharedString::from(format!("{error:#}"));
            match action {
                Action::Encrypt => {
                    let request = EncryptionRequest {
                        key: &key,
                        mode,
                        password: new_password.as_deref(),
                        encrypt_backups,
                    };
                    db.read(|conn| encryption::prepare_encryption(conn, &path, &request, &store))
                        .map_err(error)?;
                    Ok(Done::Restart)
                }
                Action::Decrypt => {
                    db.read(|conn| encryption::prepare_decryption(conn, &path, &key))
                        .map_err(error)?;
                    Ok(Done::Restart)
                }
                Action::ChangePassword | Action::UsePassword => {
                    encryption::change_protection(
                        &path,
                        &key,
                        Mode::Password,
                        new_password.as_deref(),
                        &store,
                    )
                    .map_err(error)?;
                    Ok(Done::Saved)
                }
                Action::UseKeyring => {
                    encryption::change_protection(&path, &key, Mode::Keyring, None, &store)
                        .map_err(error)?;
                    Ok(Done::Saved)
                }
                Action::ShowRecovery => Ok(Done::Reveal(recovery_text(&key))),
            }
        });
        let window_handle = window.window_handle();
        cx.spawn(async move |form, cx| {
            let result: Result<Done, SharedString> = task.await;
            let _ = form.update(cx, |form, cx| {
                form.busy = false;
                match result {
                    Ok(Done::Restart) => cx.defer(crate::restart),
                    Ok(Done::Reveal(code)) => form.revealed = Some(code),
                    Ok(Done::Saved) => {
                        app_state::push_notice(Notice::success(tr("encryption.saved")), cx);
                        let _ = window_handle.update(cx, |_, window, cx| window.close_sheet(cx));
                    }
                    Err(message) => form.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

enum Done {
    Restart,
    Saved,
    Reveal(SharedString),
}

fn recovery_text(key: &DataKey) -> SharedString {
    SharedString::from(key.recovery_code().as_str().to_string())
}

/// The typed password opens the envelope of `paraige.key`, and it is this database's key.
fn check_password(
    db_path: &std::path::Path,
    key: &DataKey,
    typed: &str,
) -> Result<(), SharedString> {
    let file = KeyFile::read(&encryption::key_file_path(db_path))
        .ok()
        .flatten()
        .and_then(|file| file.envelope)
        .ok_or_else(|| tr("unlock.damaged"))?;
    match encryption::unseal(&file, typed) {
        Ok(found) if found == *key => Ok(()),
        Ok(_) | Err(UnsealError::WrongPassword) => Err(tr("unlock.bad_password")),
        Err(UnsealError::Damaged) => Err(tr("unlock.damaged")),
    }
}

/// The recovery key, large and selectable, with a copy button.
fn recovery_box(code: &SharedString, cx: &App) -> Div {
    let copied = code.clone();
    v_flex()
        .items_start()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(
            div()
                .font_family("Menlo")
                .text_base()
                .font_weight(FontWeight::MEDIUM)
                .child(code.clone()),
        )
        .child(
            Button::new("enc-copy")
                .label(tr("encryption.copy"))
                .icon(IconName::Copy)
                .ghost()
                .xsmall()
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.to_string()));
                    app_state::push_notice(Notice::success(tr("encryption.copied")), cx);
                }),
        )
}

impl Render for EncryptionForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().gap_4();
        let action = self.action;

        // Encrypt, second step: the recovery key, before anything is changed.
        if let Some(key) = &self.new_key {
            let code = recovery_text(key);
            let noted = self.noted;
            return body
                .child(div().text_sm().child(tr("encryption.recovery_intro")))
                .child(recovery_box(&code, cx))
                .child(note(cx, tr("encryption.recovery_warning"), true))
                .child(
                    Checkbox::new("enc-noted")
                        .label(tr("encryption.noted"))
                        .checked(noted)
                        .on_click(cx.listener(|form, checked: &bool, _, cx| {
                            form.noted = *checked;
                            cx.notify();
                        })),
                )
                .child(note(cx, tr("encryption.restart_note"), false))
                .children(
                    self.error
                        .clone()
                        .map(|error| div().text_sm().text_color(cx.theme().danger).child(error)),
                )
                .child(forms::form_actions(
                    Button::new("enc-go")
                        .label(tr("encryption.encrypt_restart"))
                        .loading(self.busy)
                        .disabled(!noted || self.busy)
                        .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx))),
                    Button::new("enc-cancel")
                        .label(tr("common.cancel"))
                        .ghost()
                        .on_click(|_, window, cx| window.close_sheet(cx)),
                ));
        }

        // The recovery key, revealed.
        if let Some(code) = &self.revealed {
            return body
                .child(div().text_sm().child(tr("encryption.recovery_shown")))
                .child(recovery_box(code, cx))
                .child(note(cx, tr("encryption.recovery_warning"), true))
                .child(
                    h_flex().justify_end().child(
                        Button::new("enc-close")
                            .label(tr("common.close"))
                            .on_click(|_, window, cx| window.close_sheet(cx)),
                    ),
                );
        }

        let explanation = match action {
            Action::Encrypt => tr("encryption.encrypt_intro"),
            Action::ChangePassword => tr("encryption.change_password_intro"),
            Action::UsePassword => tr("encryption.use_password_intro"),
            Action::UseKeyring => tr("encryption.use_keyring_intro"),
            Action::ShowRecovery => tr("encryption.show_recovery_intro"),
            Action::Decrypt => tr("encryption.decrypt_intro"),
        };
        body = body.child(div().text_sm().child(explanation));

        if action == Action::Encrypt {
            let choices = vec![
                (Mode::Keyring, tr("encryption.mode_keyring")),
                (Mode::Password, tr("encryption.mode_password")),
            ];
            let form = cx.entity().downgrade();
            let mode_help = if !self.keyring_available {
                tr("encryption.keyring_unavailable")
            } else if self.mode == Mode::Keyring {
                tr("encryption.mode_keyring_help")
            } else {
                tr("encryption.mode_password_help")
            };
            let picker: gpui_kit::AnyElement = if self.keyring_available {
                filters::segmented("enc-mode", choices, self.mode, move |mode, _, cx| {
                    let mode = *mode;
                    let _ = form.update(cx, |form, cx| {
                        form.mode = mode;
                        cx.notify();
                    });
                })
                .into_any_element()
            } else {
                div()
                    .child(tr("encryption.mode_password"))
                    .into_any_element()
            };
            body = body.child(forms::form_row(
                cx,
                tr("encryption.mode"),
                v_flex()
                    .gap_1()
                    .child(picker)
                    .child(note(cx, mode_help, !self.keyring_available)),
                None,
            ));
        }
        if self.asks_current {
            body = body.child(forms::form_row(
                cx,
                tr("encryption.current_password"),
                Input::new(&self.current).mask_toggle(),
                None,
            ));
        }
        if action.sets_password(self.mode) {
            body = body
                .child(forms::form_row(
                    cx,
                    tr("encryption.new_password"),
                    Input::new(&self.new_password).mask_toggle(),
                    None,
                ))
                .child(forms::form_row(
                    cx,
                    tr("encryption.confirm_password"),
                    Input::new(&self.confirm).mask_toggle(),
                    None,
                ));
        }
        if action == Action::UsePassword {
            body = body.child(note(cx, tr("encryption.assistant_off"), true));
        }
        if action == Action::Encrypt {
            let checked = self.encrypt_backups;
            body = body.child(
                Checkbox::new("enc-backups")
                    .label(tr("encryption.encrypt_backups"))
                    .checked(checked)
                    .on_click(cx.listener(|form, checked: &bool, _, cx| {
                        form.encrypt_backups = *checked;
                        cx.notify();
                    })),
            );
        }
        if action == Action::Decrypt {
            body = body.child(note(cx, tr("encryption.decrypt_warning"), true));
        }
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        let submit_label = match action {
            Action::Encrypt => tr("common.continue"),
            Action::Decrypt => tr("encryption.decrypt_restart"),
            Action::ShowRecovery => tr("encryption.show"),
            _ => tr("common.save"),
        };
        let mut submit = Button::new("enc-submit")
            .label(submit_label)
            .loading(self.busy)
            .disabled(self.busy)
            .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx)));
        if action == Action::Decrypt {
            submit = submit.danger();
        }
        body.child(forms::form_actions(
            submit,
            Button::new("enc-cancel")
                .label(tr("common.cancel"))
                .ghost()
                .on_click(|_, window, cx| window.close_sheet(cx)),
        ))
        .w_full()
        .max_w(px(520.))
    }
}
