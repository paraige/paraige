//! Unlock screen (RUST/30-chiffrement-base.md §2.6): shown at start, instead of the main window,
//! when the database is encrypted and its key must be typed: the password (password mode), or
//! the recovery key (password forgotten, key no longer in this computer's keyring).

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_store::encryption::{self, DataKey, KeyFile, SystemKeyStore, UnsealError};

use crate::i18n::tr;

/// Why the database could not be opened by itself.
pub enum Locked {
    /// Password mode.
    Password(KeyFile),
    /// The key is not in the keyring (another computer, keyring emptied) or `paraige.key` is
    /// missing (`None`): only the recovery key opens it.
    Recovery(Option<KeyFile>),
}

impl Locked {
    fn key_file(&self) -> Option<&KeyFile> {
        match self {
            Locked::Password(file) => Some(file),
            Locked::Recovery(file) => file.as_ref(),
        }
    }
}

pub struct UnlockView {
    db_path: PathBuf,
    locked: Locked,
    password: Entity<InputState>,
    recovery: Entity<InputState>,
    /// The recovery key field is shown (always when there is no password).
    use_recovery: bool,
    error: Option<SharedString>,
    /// Failed attempts: each one waits a little longer before the next.
    failures: u32,
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

/// Opens the unlock window. Its language and theme are the ones noted in `paraige.key`.
pub fn open_window(db_path: PathBuf, locked: Locked, cx: &mut App) {
    let file = locked.key_file();
    // French unless another language was noted (the app's default, RUST/00).
    let locale = file
        .and_then(|file| file.locale.as_deref())
        .unwrap_or(paraige_core::settings::Locale::default().code())
        .to_string();
    rust_i18n::set_locale(&locale);
    gpui_kit::component::set_locale(&locale);
    let theme = file
        .and_then(|file| file.theme.as_deref())
        .and_then(paraige_core::settings::ThemePreference::from_code)
        .unwrap_or_default();
    crate::themes::apply(theme, cx);
    let mut options = crate::window_options(cx);
    options.window_bounds = Some(gpui_kit::WindowBounds::Windowed(
        gpui_kit::Bounds::centered(None, gpui_kit::size(px(520.), px(460.)), cx),
    ));
    options.window_min_size = Some(gpui_kit::size(px(420.), px(380.)));
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| UnlockView::new(db_path, locked, window, cx))
    });
    crate::after_window_opened(opened.map(|_| ()), cx);
}

impl UnlockView {
    fn new(db_path: PathBuf, locked: Locked, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr("unlock.password"))
        });
        let recovery =
            cx.new(|cx| InputState::new(window, cx).placeholder("XXXX-XXXX-XXXX-…".to_string()));
        let on_enter = |view: &mut UnlockView,
                        _: &Entity<InputState>,
                        event: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<UnlockView>| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.unlock(window, cx);
            }
        };
        let subscriptions = vec![
            cx.subscribe_in(&password, window, on_enter),
            cx.subscribe_in(&recovery, window, on_enter),
        ];
        let use_recovery = matches!(locked, Locked::Recovery(_));
        let focused = if use_recovery { &recovery } else { &password };
        focused.update(cx, |state, cx| state.focus(window, cx));
        UnlockView {
            db_path,
            locked,
            password,
            recovery,
            use_recovery,
            error: None,
            failures: 0,
            busy: false,
            _subscriptions: subscriptions,
        }
    }

    /// Checks the password (Argon2, about half a second: off the UI thread) or the recovery
    /// key; on success the main window replaces this one.
    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = if self.use_recovery {
            self.recovery.read(cx).value().trim().to_string()
        } else {
            self.password.read(cx).value().to_string()
        };
        if typed.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let db_path = self.db_path.clone();
        let use_recovery = self.use_recovery;
        let file = self.locked.key_file().cloned();
        // 0 s, then 1, 2, 4… up to 30 s after repeated failures.
        let delay = std::time::Duration::from_secs(match self.failures {
            0..=2 => 0,
            n => (1u64 << (n - 3)).min(30),
        });
        let task = cx.background_executor().spawn(async move {
            std::thread::sleep(delay);
            if use_recovery {
                encryption::recover(&db_path, &typed, file.as_ref(), &SystemKeyStore)
                    .map_err(|_| tr("unlock.bad_recovery"))
            } else {
                let envelope = file.and_then(|file| file.envelope);
                match envelope.map(|envelope| encryption::unseal(&envelope, &typed)) {
                    Some(Ok(key)) => Ok(key),
                    Some(Err(UnsealError::WrongPassword)) => Err(tr("unlock.bad_password")),
                    _ => Err(tr("unlock.damaged")),
                }
            }
        });
        let window_handle = window.window_handle();
        cx.spawn(async move |view, cx| {
            let result: Result<DataKey, SharedString> = task.await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(key) => {
                        cx.defer(move |cx| {
                            let _ = window_handle.update(cx, |_, window, _| window.remove_window());
                            crate::start(Some(key), cx);
                        });
                    }
                    Err(message) => {
                        view.failures += 1;
                        view.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for UnlockView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_password = matches!(self.locked, Locked::Password(_));
        let (intro, field) = if self.use_recovery {
            let intro = if has_password {
                tr("unlock.recovery_intro")
            } else {
                tr("unlock.no_key_intro")
            };
            (intro, Input::new(&self.recovery))
        } else {
            (tr("unlock.intro"), Input::new(&self.password).mask_toggle())
        };
        let mut body = v_flex()
            .w_full()
            .max_w(px(360.))
            .gap_3()
            .child(
                Icon::new(IconName::Lock)
                    .size(px(28.))
                    .text_color(cx.theme().primary),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("unlock.title")),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(intro),
            )
            .child(field.disabled(self.busy))
            .child(
                Button::new("unlock")
                    .primary()
                    .label(if self.busy {
                        tr("unlock.checking")
                    } else {
                        tr("unlock.button")
                    })
                    .loading(self.busy)
                    .disabled(self.busy)
                    .on_click(cx.listener(|view, _, window, cx| view.unlock(window, cx))),
            );
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if has_password {
            let label = if self.use_recovery {
                tr("unlock.use_password")
            } else {
                tr("unlock.lost_password")
            };
            body = body.child(
                Button::new("unlock-switch")
                    .ghost()
                    .small()
                    .label(label)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.use_recovery = !view.use_recovery;
                        view.error = None;
                        let focused = if view.use_recovery {
                            &view.recovery
                        } else {
                            &view.password
                        };
                        focused.update(cx, |state, cx| state.focus(window, cx));
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .p_8()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(body)
    }
}
