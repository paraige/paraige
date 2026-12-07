//! First launch (RUST/25-distribution.md §1): shown instead of the Home page while there is no
//! owner or no account. Three steps, each using the usual writes: who is followed, their bank
//! and first account, then the first statement import. Or restore a backup.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};
use paraige_core::Decimal;
use paraige_core::admin::{self, STARTER_CATEGORIES, SUGGESTED_BANKS};
use paraige_core::model::{AccountType, Category, NewAccount};
use paraige_core::ownership::sole_owner;
use paraige_core::settings::Locale;
use paraige_core::text::search_key;

use crate::app_state;
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::text_input;
use crate::ui::forms::{self, Choice, ChoiceSelect};
use crate::ui::layout;

/// The step a validation error belongs to.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Owner,
    Account,
}

pub struct Welcome {
    owner_name: Entity<InputState>,
    bank_name: Entity<InputState>,
    account_name: Entity<InputState>,
    account_type: ChoiceSelect,
    error: Option<(Step, &'static str)>,
    /// Language the fields were built in: they are built again when it changes (the language
    /// is often switched on this very page, before typing anything).
    locale: Locale,
}

impl Welcome {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Welcome {
            owner_name: text_input("", &tr("welcome.owner_placeholder"), window, cx),
            bank_name: text_input("", &tr("welcome.bank_placeholder"), window, cx),
            account_name: text_input(&tr("welcome.account_default"), "", window, cx),
            account_type: account_types(Some(0), window, cx),
            error: None,
            locale: crate::ui::locale(cx),
        }
    }

    /// The language changed: placeholders, default account name and types in the new one;
    /// what was typed is kept.
    fn follow_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let locale = crate::ui::locale(cx);
        if locale == self.locale {
            return;
        }
        let old_default =
            rust_i18n::t!("welcome.account_default", locale = self.locale.code()).into_owned();
        self.locale = locale;
        let owner = self.owner_name.read(cx).value().to_string();
        let bank = self.bank_name.read(cx).value().to_string();
        let mut account = self.account_name.read(cx).value().to_string();
        if account == old_default {
            account = tr("welcome.account_default").to_string();
        }
        let kind = forms::selected_value(&self.account_type, cx).flatten();
        self.owner_name = text_input(&owner, &tr("welcome.owner_placeholder"), window, cx);
        self.bank_name = text_input(&bank, &tr("welcome.bank_placeholder"), window, cx);
        self.account_name = text_input(&account, "", window, cx);
        self.account_type = account_types(kind.or(Some(0)), window, cx);
    }

    fn create_owner(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let name = self.owner_name.read(cx).value().to_string();
        match admin::validate_owner_name(&snapshot, &name, None) {
            Err(key) => self.error = Some((Step::Owner, key)),
            Ok(name) => {
                self.error = None;
                // A new database starts with a few categories, in the app's language, so the
                // first import has something to choose besides "Uncategorized".
                let starters: Vec<Category> = if snapshot.categories.is_empty() {
                    STARTER_CATEGORIES
                        .iter()
                        .map(|starter| Category {
                            id: 0,
                            name: tr(starter.key).to_string(),
                            fixed_charge: starter.fixed_charge,
                            income: starter.income,
                            transfer: starter.transfer,
                            investment: starter.investment,
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                app_state::run_write(cx, tr("admin.save_failed"), move |db| {
                    db.write(|conn| {
                        paraige_store::owners::insert(conn, &name)?;
                        for category in &starters {
                            paraige_store::categories::insert_with_flags(conn, category)?;
                        }
                        Ok(())
                    })
                });
            }
        }
        cx.notify();
    }

    /// Creates the bank if it does not exist yet (same name, case and accents ignored), then
    /// the account, owned 100 % by the first owner.
    fn create_account(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let Some(owner) = snapshot.owners.first().map(|owner| owner.id) else {
            return;
        };
        let bank_name = self.bank_name.read(cx).value().trim().to_string();
        let name = self.account_name.read(cx).value().trim().to_string();
        if bank_name.is_empty() || name.is_empty() {
            self.error = Some((Step::Account, "admin.error.required"));
            cx.notify();
            return;
        }
        let existing_bank = snapshot
            .banks
            .iter()
            .find(|bank| search_key(&bank.name) == search_key(&bank_name))
            .map(|bank| bank.id);
        let account_type = forms::selected_value(&self.account_type, cx)
            .flatten()
            .and_then(|index| AccountType::ALL.get(index as usize).copied())
            .unwrap_or(AccountType::ALL[0]);
        self.error = None;
        app_state::run_write(cx, tr("admin.save_failed"), move |db| {
            db.write(|conn| {
                let bank_id = match existing_bank {
                    Some(id) => id,
                    None => paraige_store::banks::insert(conn, &bank_name, None)?,
                };
                let account = NewAccount {
                    owners: sole_owner(owner),
                    bank_id: Some(bank_id),
                    name: name.clone(),
                    account_type,
                    iban: None,
                    currency: "EUR".to_string(),
                    opened_on: None,
                    closed_on: None,
                    interest_rate: Decimal::ZERO,
                    blocked_until: None,
                };
                paraige_store::accounts::insert(conn, &account).map(|_| ())
            })
        });
        cx.notify();
    }

    /// Up to 8 suggested banks matching what is typed.
    fn bank_chips(&self, cx: &Context<Self>) -> Div {
        let typed = search_key(&self.bank_name.read(cx).value());
        let mut chips = h_flex().flex_wrap().gap_1();
        for (index, bank) in SUGGESTED_BANKS
            .iter()
            .copied()
            .filter(|bank| search_key(bank).contains(&typed))
            .take(8)
            .enumerate()
        {
            let input = self.bank_name.clone();
            chips = chips.child(
                Button::new(("welcome-bank", index))
                    .label(bank)
                    .ghost()
                    .xsmall()
                    .on_click(move |_, window, cx| {
                        input.update(cx, |input, cx| input.set_value(bank, window, cx));
                    }),
            );
        }
        chips
    }

    fn error_for(&self, step: Step, cx: &App) -> Option<Div> {
        self.error
            .filter(|(s, _)| *s == step)
            .map(|(_, key)| div().text_sm().text_color(cx.theme().danger).child(tr(key)))
    }
}

/// The account types, in the current language.
fn account_types(selected: Option<i64>, window: &mut Window, cx: &mut App) -> ChoiceSelect {
    let types: Vec<Choice> = AccountType::ALL
        .iter()
        .enumerate()
        .map(|(index, kind)| Choice::new(tr(kind.i18n_key()), Some(index as i64)))
        .collect();
    forms::choice_select(types, Some(selected), window, cx)
}

/// One step: its number (or a check once done), its title, its content.
fn step(cx: &App, number: usize, done: bool, title: SharedString, body: AnyElement) -> Div {
    let marker = if done {
        div()
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(cx.theme().success)
            .text_color(cx.theme().success_foreground)
            .child(Icon::new(IconName::Check).small())
    } else {
        div()
            .size(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(number.to_string())
    };
    h_flex()
        .items_start()
        .gap_4()
        .py_3()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(marker)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(body),
        )
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_locale(window, cx);
        let data = app_state::data(cx);
        let snapshot = data.snapshot.clone();
        let db_path = crate::paths::shown(data.db.path());
        let owner = snapshot.owners.first().cloned();
        let has_account = !snapshot.accounts.is_empty();
        let muted = cx.theme().muted_foreground;

        // ① Who is followed.
        let owner_body = match &owner {
            Some(owner) => div()
                .text_sm()
                .text_color(muted)
                .child(
                    rust_i18n::t!("welcome.owner_done", name = owner.display_name.clone())
                        .into_owned(),
                )
                .into_any_element(),
            None => v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(tr("welcome.owner_help")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .w(px(260.))
                                .child(Input::new(&self.owner_name).small()),
                        )
                        .child(
                            Button::new("welcome-owner")
                                .label(tr("welcome.create"))
                                .primary()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| this.create_owner(cx))),
                        ),
                )
                .children(self.error_for(Step::Owner, cx))
                .into_any_element(),
        };

        // ② Bank and first account.
        let account_body = if has_account {
            let names: Vec<String> = snapshot.accounts.iter().map(|a| a.name.clone()).collect();
            div()
                .text_sm()
                .text_color(muted)
                .child(names.join(" · "))
                .into_any_element()
        } else {
            let enabled = owner.is_some();
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(tr("welcome.account_help")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(div().w(px(220.)).child(Input::new(&self.bank_name).small()))
                        .child(
                            div()
                                .w(px(200.))
                                .child(Input::new(&self.account_name).small()),
                        )
                        .child(
                            div()
                                .w(px(200.))
                                .child(Select::new(&self.account_type).small()),
                        )
                        .child(
                            Button::new("welcome-account")
                                .label(tr("welcome.create"))
                                .primary()
                                .small()
                                .disabled(!enabled)
                                .on_click(cx.listener(|this, _, _, cx| this.create_account(cx))),
                        ),
                )
                .child(self.bank_chips(cx))
                .children(self.error_for(Step::Account, cx))
                .into_any_element()
        };

        // ③ First transactions.
        let import_body = v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("welcome.import_help")),
            )
            .child(
                h_flex().child(
                    Button::new("welcome-import")
                        .label(tr("welcome.import"))
                        .icon(IconName::Upload)
                        .small()
                        .disabled(!has_account)
                        .on_click(|_, _, cx| app_state::navigate_to(Route::Import, cx)),
                ),
            )
            .into_any_element();

        let body = v_flex()
            .max_w(px(860.))
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .pb_2()
                    .child(rust_i18n::t!("welcome.local", path = db_path).into_owned()),
            )
            .child(step(
                cx,
                1,
                owner.is_some(),
                tr("welcome.step_owner"),
                owner_body,
            ))
            .child(step(
                cx,
                2,
                has_account,
                tr("welcome.step_account"),
                account_body,
            ))
            .child(step(cx, 3, false, tr("welcome.step_import"), import_body))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().text_sm().text_color(muted).child(tr("welcome.or")))
                    .child(
                        Button::new("welcome-restore")
                            .label(tr("backup.restore"))
                            .icon(IconName::Undo2)
                            .small()
                            .on_click(|_, window, cx| crate::backups::restore(window, cx)),
                    ),
            );
        layout::card(cx, Some(tr("home.welcome_title")), body)
    }
}
