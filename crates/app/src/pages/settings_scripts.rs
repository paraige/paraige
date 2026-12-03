//! Settings › Cours des actifs › Scripts et programmes (RUST/17b-scripts-cours.md): Lua scripts
//! (bundled, or the user's in the scripts folder) and external programs (`local.json`).

use std::collections::BTreeMap;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, WeakEntity, Window, div, px,
};
use paraige_core::model::PriceSource;
use paraige_store::local_config::{self, StoredCommand};

use crate::app_state::{self, Notice};
use crate::i18n::tr;
use crate::pages::admin_forms::{note, open_sheet, text_input};
use crate::pages::settings::SettingsPage;
use crate::price_fetcher;
use crate::ui::{feedback, forms, layout, locale};

impl SettingsPage {
    /// Re-reads the scripts folder and `local.json`.
    pub(super) fn reload_extensions(&mut self, cx: &mut Context<Self>) {
        self.scripts = paraige_fetch::script::list(price_fetcher::scripts_dir().as_deref());
        self.commands = price_fetcher::load_local(cx).commands;
        cx.notify();
    }

    /// Scripts, then programs.
    pub(super) fn render_extensions(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let page = cx.entity().downgrade();
        let language = locale(cx).code();

        // --- Lua scripts -----------------------------------------------------------------
        let dir = price_fetcher::scripts_dir();
        let open_dir = dir.clone();
        let mut scripts = v_flex().gap_2().child(
            h_flex()
                .gap_2()
                .items_center()
                .child(layout::section_title(cx, tr("settings.scripts")))
                .child(div().flex_1())
                .child(
                    Button::new("open-scripts")
                        .label(tr("settings.open_scripts"))
                        .icon(IconName::FolderOpen)
                        .small()
                        .on_click(move |_, _, cx| {
                            if let Some(dir) = &open_dir {
                                let _ = std::fs::create_dir_all(dir);
                                cx.open_with_system(dir);
                            }
                        }),
                )
                .child(
                    Button::new("reload-scripts")
                        .label(tr("settings.reload_scripts"))
                        .icon(IconName::RefreshCw)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.reload_extensions(cx))),
                ),
        );
        scripts = scripts.child(
            div()
                .text_sm()
                .text_color(muted)
                .child(tr("settings.scripts_help")),
        );
        for script in &self.scripts {
            let kind = if script.bundled {
                tr("settings.script_bundled")
            } else {
                tr("settings.script_user")
            };
            let types = script
                .types
                .iter()
                .map(|asset_type| tr(asset_type.i18n_key()).to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let detail: SharedString = match &script.error {
                Some(error) => format!("⚠ {error}").into(),
                None => script.help_in(language).to_string().into(),
            };
            let mut row = h_flex()
                .gap_3()
                .items_start()
                .text_sm()
                .child(
                    v_flex()
                        .w(px(200.))
                        .child(div().child(format!("{} ({})", script.label, script.name)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{kind} · {types}")),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if script.error.is_some() {
                            cx.theme().danger
                        } else {
                            muted
                        })
                        .child(detail),
                );
            if script.bundled
                && let Some(dir) = dir.clone()
            {
                let name = script.name.clone();
                let page = page.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("customize-{name}")))
                        .label(tr("settings.customize_script"))
                        .ghost()
                        .small()
                        .on_click(move |_, _, cx| {
                            customize(&name, &dir, cx);
                            page.update(cx, |page, cx| page.reload_extensions(cx)).ok();
                        }),
                );
            }
            scripts = scripts.child(row);
        }

        // --- External programs -----------------------------------------------------------
        let add_page = page.clone();
        let mut programs = v_flex().gap_2().child(
            h_flex()
                .gap_2()
                .items_center()
                .child(layout::section_title(cx, tr("settings.programs")))
                .child(div().flex_1())
                .child(
                    Button::new("add-program")
                        .label(tr("settings.add_program"))
                        .icon(IconName::Plus)
                        .small()
                        .on_click(move |_, window, cx| {
                            CommandForm::open(add_page.clone(), None, window, cx)
                        }),
                ),
        );
        programs = programs.child(
            div()
                .text_sm()
                .text_color(muted)
                .child(tr("settings.programs_help")),
        );
        programs = programs.child(
            div()
                .p_2()
                .rounded_md()
                .bg(cx.theme().muted)
                .text_xs()
                .font_family("Menlo")
                .child(tr("settings.programs_contract")),
        );
        let snapshot = app_state::data(cx).snapshot.clone();
        for (index, (name, command)) in self.commands.iter().enumerate() {
            let used = snapshot
                .assets
                .iter()
                .filter(|asset| asset.price_source == PriceSource::Command(name.clone()))
                .count();
            let line = format!(
                "{} {}",
                command.program,
                local_config::join_args(&command.args)
            );
            let (edit_page, delete_page) = (page.clone(), page.clone());
            let (edit_name, delete_name) = (name.clone(), name.clone());
            programs = programs.child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .text_sm()
                    .child(div().w(px(140.)).child(name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .font_family("Menlo")
                            .child(line),
                    )
                    .child(
                        div().text_xs().text_color(muted).child(
                            rust_i18n::t!("settings.program_used", count = used).into_owned(),
                        ),
                    )
                    .child(
                        Button::new(ElementId::NamedInteger("edit-program".into(), index as u64))
                            .label(tr("admin.edit"))
                            .ghost()
                            .small()
                            .on_click(move |_, window, cx| {
                                CommandForm::open(
                                    edit_page.clone(),
                                    Some(edit_name.clone()),
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .child(
                        Button::new(ElementId::NamedInteger(
                            "delete-program".into(),
                            index as u64,
                        ))
                        .label(tr("admin.delete"))
                        .ghost()
                        .small()
                        .on_click(move |_, window, cx| {
                            let name = delete_name.clone();
                            let page = delete_page.clone();
                            feedback::confirm_dialog(
                                window,
                                cx,
                                tr("settings.delete_program"),
                                rust_i18n::t!("settings.delete_program_message", count = used)
                                    .into_owned(),
                                tr("admin.delete"),
                                true,
                                move |_, cx| {
                                    update_commands(cx, |commands| {
                                        commands.remove(&name);
                                    });
                                    page.update(cx, |page, cx| page.reload_extensions(cx)).ok();
                                },
                            );
                        }),
                    ),
            );
        }
        v_flex().gap_5().child(scripts).child(programs)
    }
}

/// Copies a bundled script into the user's folder (if not there yet) and opens it.
fn customize(name: &str, dir: &std::path::Path, cx: &mut App) {
    let Some(code) = paraige_fetch::script::bundled_source(name) else {
        return;
    };
    let path = dir.join(format!("{name}.lua"));
    let written = std::fs::create_dir_all(dir).and_then(|()| {
        if path.exists() {
            Ok(())
        } else {
            std::fs::write(&path, code)
        }
    });
    match written {
        Ok(()) => cx.open_with_system(&path),
        Err(error) => {
            app_state::push_notice(Notice::error(format!("{}: {error}", path.display())), cx)
        }
    }
}

/// Changes the programs of `local.json` and saves it. Errors become a notice.
fn update_commands(
    cx: &mut App,
    change: impl FnOnce(&mut BTreeMap<String, StoredCommand>),
) -> bool {
    let saved = local_config::default_path().and_then(|path| {
        let mut config = local_config::load(&path)?;
        change(&mut config.commands);
        local_config::save(&path, &config)
    });
    match saved {
        Ok(()) => true,
        Err(error) => {
            log::error!("cannot save the programs: {error:#}");
            app_state::push_notice(Notice::error(format!("{error:#}")), cx);
            false
        }
    }
}

/// New program (`existing: None`) or edit one (its name cannot change: assets refer to it).
struct CommandForm {
    page: WeakEntity<SettingsPage>,
    existing: Option<String>,
    name: Entity<InputState>,
    program: Entity<InputState>,
    args: Entity<InputState>,
    timeout: Entity<InputState>,
    name_error: Option<SharedString>,
    program_error: Option<SharedString>,
    timeout_error: Option<SharedString>,
}

impl CommandForm {
    fn open(
        page: WeakEntity<SettingsPage>,
        existing: Option<String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let command = existing
            .as_ref()
            .and_then(|name| price_fetcher::load_local(cx).commands.get(name).cloned())
            .unwrap_or_default();
        let name = text_input(existing.as_deref().unwrap_or(""), "argus", window, cx);
        let program = text_input(&command.program, "/usr/bin/ruby", window, cx);
        let args = text_input(
            &local_config::join_args(&command.args),
            "/Users/moi/argus.rb --rapide",
            window,
            cx,
        );
        let timeout = text_input(
            &command
                .timeout_s
                .unwrap_or(paraige_core::price_fetch::DEFAULT_COMMAND_TIMEOUT_S)
                .to_string(),
            "",
            window,
            cx,
        );
        let title = if existing.is_some() {
            tr("settings.edit_program")
        } else {
            tr("settings.add_program")
        };
        let form = cx.new(|_| CommandForm {
            page,
            existing,
            name,
            program,
            args,
            timeout,
            name_error: None,
            program_error: None,
            timeout_error: None,
        });
        open_sheet(title, form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = match &self.existing {
            Some(name) => name.clone(),
            None => self.name.read(cx).value().trim().to_string(),
        };
        let program = self.program.read(cx).value().trim().to_string();
        let args = local_config::split_args(&self.args.read(cx).value());
        let timeout = self.timeout.read(cx).value().trim().parse::<u64>();
        let taken =
            self.existing.is_none() && price_fetcher::load_local(cx).commands.contains_key(&name);
        self.name_error = if !local_config::is_valid_command_name(&name) {
            Some(tr("settings.error.program_name"))
        } else if taken {
            Some(tr("settings.error.program_taken"))
        } else {
            None
        };
        self.program_error = program.is_empty().then(|| tr("admin.error.required"));
        self.timeout_error = match timeout {
            Ok(1..=3600) => None,
            _ => Some(tr("settings.error.program_timeout")),
        };
        cx.notify();
        let (None, None, None, Ok(timeout_s)) = (
            &self.name_error,
            &self.program_error,
            &self.timeout_error,
            timeout,
        ) else {
            return;
        };
        let command = StoredCommand {
            program,
            args,
            timeout_s: Some(timeout_s),
        };
        if update_commands(cx, |commands| {
            commands.insert(name, command);
        }) {
            self.page
                .update(cx, |page, cx| page.reload_extensions(cx))
                .ok();
            window.close_sheet(cx);
        }
    }
}

impl Render for CommandForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name: gpui_kit::AnyElement = match &self.existing {
            Some(name) => div().child(name.clone()).into_any_element(),
            None => Input::new(&self.name).into_any_element(),
        };
        v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("settings.program_name"),
                v_flex().gap_1().child(name).child(note(
                    cx,
                    tr("settings.program_name_help"),
                    false,
                )),
                self.name_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("settings.program_path"),
                Input::new(&self.program),
                self.program_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("settings.program_args"),
                v_flex().gap_1().child(Input::new(&self.args)).child(note(
                    cx,
                    tr("settings.program_args_help"),
                    false,
                )),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("settings.program_timeout"),
                div().w(px(120.)).child(Input::new(&self.timeout)),
                self.timeout_error.as_ref(),
            ))
            .child(note(cx, tr("settings.program_warning"), true))
            .child(forms::form_actions(
                Button::new("save")
                    .label(tr("common.save"))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::new("cancel")
                    .label(tr("common.cancel"))
                    .ghost()
                    .on_click(|_, window, cx| window.close_sheet(cx)),
            ))
    }
}
