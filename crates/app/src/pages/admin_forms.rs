//! Forms of the administration screens, shown in a side sheet: owner, bank, account
//! (RUST/13-admin-detenteurs-banques-comptes.md). Each form is an entity: it keeps its fields
//! and errors while the sheet is open.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::calendar::Date as CalendarDate;
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::Select;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::admin::{self, SUGGESTED_BANKS};
use paraige_core::analytics::budgets;
use paraige_core::analytics::tx_query::{CategoryFilter, TxFilter};
use paraige_core::assets_admin::{self, CatalogItem, GOLD_CATALOG, SILVER_CATALOG};
use paraige_core::decimal;
use paraige_core::ids::{AccountId, AssetId, BankId, CategoryId, OwnerId};
use paraige_core::model::{
    Account, AccountType, Asset, AssetType, NewAccount, NewAsset, NewTrade, PriceSource, TradeSide,
};
use paraige_core::ownership::{OwnerShare, sole_owner};
use paraige_core::price_fetch::FetchJob;
use paraige_core::text::search_key;
use paraige_core::{Date, Decimal, Money, dates, format};
use paraige_fetch::ScriptInfo;

use crate::app_state;
use crate::i18n::tr;
use crate::price_fetcher;
use crate::ui::forms::{self, Choice, ChoiceSelect, OwnershipEditor};
use crate::ui::{feedback, filters, locale};

/// Width of the side sheet of the forms.
const SHEET_WIDTH: f32 = 480.;

/// Opens `form` in a side sheet titled `title`.
pub fn open_sheet<F: Render>(
    title: SharedString,
    form: Entity<F>,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_sheet(cx, move |sheet, _, _| {
        sheet
            .title(title.clone())
            .size(px(SHEET_WIDTH))
            .child(form.clone())
    });
}

/// Small grey text under a field or a button (help, warning, why it is disabled).
pub fn note(cx: &App, text: impl Into<SharedString>, warning: bool) -> Div {
    let color = if warning {
        cx.theme().warning
    } else {
        cx.theme().muted_foreground
    };
    div().text_xs().text_color(color).child(text.into())
}

/// A text field pre-filled with `value`.
pub fn text_input(
    value: &str,
    placeholder: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let (value, placeholder) = (value.to_string(), placeholder.to_string());
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

/// A date field in the language's format (dd/mm/yyyy, yyyy-mm-dd), empty or set to `date`.
pub fn date_input(
    date: Option<Date>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DatePickerState> {
    let pattern = format::date_pattern(locale(cx));
    cx.new(|cx| {
        let mut state = DatePickerState::new(window, cx).date_format(pattern);
        if let Some(date) = date {
            state.set_date(date, window, cx);
        }
        state
    })
}

/// The date chosen in a date field, if any.
pub fn picked_date(state: &Entity<DatePickerState>, cx: &App) -> Option<Date> {
    match state.read(cx).date() {
        CalendarDate::Single(date) => date,
        CalendarDate::Range(start, _) => start,
    }
}

/// A "Supprimer" button disabled with its reason when something still refers to the item.
/// `blocked_reason` is shown under the button; `blocked` alone disables it (the page shows
/// the reason elsewhere).
pub fn delete_button(
    cx: &App,
    blocked_reason: Option<SharedString>,
    blocked: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let button = Button::new("delete")
        .label(tr("admin.delete"))
        .danger()
        .small()
        .disabled(blocked || blocked_reason.is_some())
        .on_click(move |_, window, cx| on_click(window, cx));
    let mut block = v_flex().gap_1().items_start().child(button);
    if let Some(reason) = blocked_reason {
        block = block.child(note(cx, reason, false));
    }
    block
}

// ---------------------------------------------------------------------------------------------
// Owner
// ---------------------------------------------------------------------------------------------

/// New owner (`id: None`) or rename / delete an owner.
pub struct OwnerForm {
    id: Option<OwnerId>,
    name: Entity<InputState>,
    error: Option<SharedString>,
}

impl OwnerForm {
    pub fn open(id: Option<OwnerId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let current = id
            .and_then(|id| snapshot.owner(id))
            .map(|owner| owner.display_name.clone())
            .unwrap_or_default();
        let name = text_input(&current, "", window, cx);
        let form = cx.new(|_| OwnerForm {
            id,
            name,
            error: None,
        });
        let title = if id.is_some() {
            tr("admin.owner_edit")
        } else {
            tr("admin.owner_new")
        };
        open_sheet(title, form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let name = match admin::validate_owner_name(&snapshot, &self.name.read(cx).value(), self.id)
        {
            Ok(name) => name,
            Err(key) => {
                self.error = Some(tr(key));
                cx.notify();
                return;
            }
        };
        let id = self.id;
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match id {
                    Some(id) => paraige_store::owners::rename(conn, id, &name),
                    None => paraige_store::owners::insert(conn, &name).map(|_| ()),
                })
            },
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for OwnerForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().gap_4().child(forms::form_row(
            cx,
            tr("admin.owner_name"),
            Input::new(&self.name),
            self.error.as_ref(),
        ));
        if let Some(id) = self.id {
            let usage = admin::owner_usage(&app_state::data(cx).snapshot, id);
            let reason = (!usage.can_delete()).then(|| {
                rust_i18n::t!(
                    "admin.owner_in_use",
                    accounts = usage.accounts,
                    trades = usage.trades,
                    loans = usage.loans
                )
                .into_owned()
                .into()
            });
            body = body.child(delete_button(cx, reason, false, move |window, cx| {
                feedback::confirm_dialog(
                    window,
                    cx,
                    tr("admin.owner_delete_title"),
                    tr("admin.delete_message"),
                    tr("admin.delete"),
                    true,
                    move |window, cx| {
                        super::admin_owner_groups::forget_default_holder(
                            paraige_core::ownership::Holder::Owner(id),
                            cx,
                        );
                        app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                            db.write(|conn| paraige_store::owners::delete(conn, id))
                        });
                        window.close_sheet(cx);
                    },
                );
            }));
        }
        body.child(forms::form_actions(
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

// ---------------------------------------------------------------------------------------------
// Bank
// ---------------------------------------------------------------------------------------------

/// New bank (`id: None`) or edit a bank. Suggestions of French banks under the name.
pub struct BankForm {
    id: Option<BankId>,
    name: Entity<InputState>,
    country: Entity<InputState>,
    name_error: Option<SharedString>,
    country_error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl BankForm {
    pub fn open(id: Option<BankId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let bank = id.and_then(|id| snapshot.bank(id)).cloned();
        let name = text_input(
            bank.as_ref().map_or("", |bank| bank.name.as_str()),
            "BoursoBank",
            window,
            cx,
        );
        let country = text_input(
            bank.as_ref()
                .and_then(|bank| bank.country_code.as_deref())
                .unwrap_or(if id.is_none() { "FR" } else { "" }),
            "FR",
            window,
            cx,
        );
        let form = cx.new(|cx| {
            // The suggestions follow what is typed.
            let subscription = cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify());
            BankForm {
                id,
                name,
                country,
                name_error: None,
                country_error: None,
                _subscriptions: vec![subscription],
            }
        });
        let title = if id.is_some() {
            tr("admin.bank_edit")
        } else {
            tr("admin.bank_new")
        };
        open_sheet(title, form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let name = admin::validate_bank_name(&snapshot, &self.name.read(cx).value(), self.id);
        let country = admin::validate_country_code(&self.country.read(cx).value());
        self.name_error = name.as_ref().err().map(|key| tr(key));
        self.country_error = country.as_ref().err().map(|key| tr(key));
        cx.notify();
        let (Ok(name), Ok(country)) = (name, country) else {
            return;
        };
        let id = self.id;
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match id {
                    Some(id) => paraige_store::banks::update(
                        conn,
                        &paraige_core::model::Bank {
                            id,
                            name: name.clone(),
                            country_code: country.clone(),
                        },
                    ),
                    None => {
                        paraige_store::banks::insert(conn, &name, country.as_deref()).map(|_| ())
                    }
                })
            },
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }

    /// Up to 6 suggested banks matching what is typed, and not created yet.
    fn suggestions(&self, cx: &App) -> Vec<&'static str> {
        let snapshot = &app_state::data(cx).snapshot;
        let typed = search_key(&self.name.read(cx).value());
        SUGGESTED_BANKS
            .iter()
            .copied()
            .filter(|bank| search_key(bank).contains(&typed))
            .filter(|bank| {
                !snapshot
                    .banks
                    .iter()
                    .any(|existing| search_key(&existing.name) == search_key(bank))
            })
            .take(6)
            .collect()
    }
}

impl Render for BankForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut chips = h_flex().flex_wrap().gap_1();
        if self.id.is_none() {
            for (index, bank) in self.suggestions(cx).into_iter().enumerate() {
                let input = self.name.clone();
                chips = chips.child(
                    Button::new(("bank-suggestion", index))
                        .label(bank)
                        .ghost()
                        .xsmall()
                        .on_click(move |_, window, cx| {
                            input.update(cx, |input, cx| input.set_value(bank, window, cx));
                        }),
                );
            }
        }
        let mut body = v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("admin.bank_name"),
                v_flex().gap_1().child(Input::new(&self.name)).child(chips),
                self.name_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("admin.country"),
                div().w(px(80.)).child(Input::new(&self.country)),
                self.country_error.as_ref(),
            ));
        if let Some(id) = self.id {
            let usage = admin::bank_usage(&app_state::data(cx).snapshot, id);
            let reason = (!usage.can_delete()).then(|| {
                rust_i18n::t!(
                    "admin.bank_in_use",
                    accounts = usage.accounts,
                    formats = usage.csv_formats
                )
                .into_owned()
                .into()
            });
            body = body.child(delete_button(cx, reason, false, move |window, cx| {
                feedback::confirm_dialog(
                    window,
                    cx,
                    tr("admin.bank_delete_title"),
                    tr("admin.delete_message"),
                    tr("admin.delete"),
                    true,
                    move |window, cx| {
                        app_state::run_write_then(
                            cx,
                            tr("admin.delete_failed"),
                            move |db| db.write(|conn| paraige_store::banks::delete(conn, id)),
                            |_, cx| app_state::navigate_to(crate::nav::Route::AdminBanks, cx),
                        );
                        window.close_sheet(cx);
                    },
                );
            }));
        }
        body.child(forms::form_actions(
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

// ---------------------------------------------------------------------------------------------
// Account
// ---------------------------------------------------------------------------------------------

/// New account (`existing: None`) or edit one. The bank can be created in the same write
/// ("+ Nouvelle banque…").
pub struct AccountForm {
    existing: Option<Account>,
    owners: Entity<OwnershipEditor>,
    bank: ChoiceSelect,
    new_bank: Entity<InputState>,
    name: Entity<InputState>,
    account_type: ChoiceSelect,
    iban: Entity<InputState>,
    currency: ChoiceSelect,
    rate: Entity<InputState>,
    opened_on: Entity<DatePickerState>,
    closed_on: Entity<DatePickerState>,
    blocked_until: Entity<DatePickerState>,
    errors: AccountErrors,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
struct AccountErrors {
    owners: Option<SharedString>,
    bank: Option<SharedString>,
    name: Option<SharedString>,
    account_type: Option<SharedString>,
    rate: Option<SharedString>,
    dates: Option<SharedString>,
}

impl AccountForm {
    /// `owner`: preset owner of a new account (the group where "Ajouter" was clicked).
    pub fn open(id: Option<AccountId>, owner: Option<OwnerId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let existing = id.and_then(|id| snapshot.account(id)).cloned();
        let locale = locale(cx);
        let initial_owners: Vec<OwnerShare> = match (&existing, owner) {
            (Some(account), _) => account.owners.clone(),
            (None, Some(owner)) => sole_owner(owner),
            (None, None) => snapshot
                .owners
                .first()
                .map(|owner| sole_owner(owner.id))
                .unwrap_or_default(),
        };
        let owners = cx.new(|cx| OwnershipEditor::new(&initial_owners, window, cx));
        let bank = forms::choice_select(
            forms::bank_choices(&snapshot),
            match &existing {
                Some(account) => account.bank_id.map(Some),
                // A new account, a single bank: most likely that one.
                None => match snapshot.banks.as_slice() {
                    [only] => Some(Some(only.id)),
                    _ => None,
                },
            },
            window,
            cx,
        );
        let type_choices: Vec<Choice> = AccountType::ALL
            .iter()
            .enumerate()
            .map(|(index, account_type)| {
                Choice::new(tr(account_type.i18n_key()), Some(index as i64))
            })
            .collect();
        let type_index = existing.as_ref().map_or(0, |account| {
            AccountType::ALL
                .iter()
                .position(|candidate| *candidate == account.account_type)
                .unwrap_or(0)
        });
        let account_type =
            forms::choice_select(type_choices, Some(Some(type_index as i64)), window, cx);
        let rate_text = existing.as_ref().map_or_else(String::new, |account| {
            format::decimal(account.interest_rate * Decimal::ONE_HUNDRED, 2, locale)
        });
        let new_bank = text_input("", "", window, cx);
        let name = text_input(
            existing.as_ref().map_or("", |account| &account.name),
            "",
            window,
            cx,
        );
        let iban = text_input(
            existing
                .as_ref()
                .and_then(|account| account.iban.as_deref())
                .unwrap_or(""),
            "FR76 …",
            window,
            cx,
        );
        let currency = forms::currency_select(
            existing.as_ref().map_or("EUR", |account| &account.currency),
            window,
            cx,
        );
        let rate = text_input(&rate_text, "0", window, cx);
        let opened_on = date_input(
            existing.as_ref().and_then(|account| account.opened_on),
            window,
            cx,
        );
        let closed_on = date_input(
            existing.as_ref().and_then(|account| account.closed_on),
            window,
            cx,
        );
        let blocked_until = date_input(
            existing.as_ref().and_then(|account| account.blocked_until),
            window,
            cx,
        );
        let form = cx.new(|cx| {
            // Warnings (IBAN, same name) and the new bank field follow what is entered.
            let subscriptions = vec![
                cx.observe(&bank, |_, _, cx| cx.notify()),
                cx.observe(&owners, |_, _, cx| cx.notify()),
                cx.observe(&currency, |_, _, cx| cx.notify()),
                // The deferred debit card note follows the chosen type.
                cx.observe(&account_type, |_, _, cx| cx.notify()),
                cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
                cx.subscribe(&iban, |_, _, _: &InputEvent, cx| cx.notify()),
            ];
            AccountForm {
                existing,
                owners,
                bank,
                new_bank,
                name,
                account_type,
                iban,
                currency,
                rate,
                opened_on,
                closed_on,
                blocked_until,
                errors: AccountErrors::default(),
                _subscriptions: subscriptions,
            }
        });
        let title = if id.is_some() {
            tr("admin.account_edit")
        } else {
            tr("admin.account_new")
        };
        open_sheet(title, form, window, cx);
    }

    /// "+ Nouvelle banque…" is chosen.
    fn wants_new_bank(&self, cx: &App) -> bool {
        forms::selected_value(&self.bank, cx) == Some(None)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut errors = AccountErrors::default();

        let owners = self
            .owners
            .read(cx)
            .value(cx)
            .map_err(|error| errors.owners = Some(error));
        let new_bank_name = if self.wants_new_bank(cx) {
            match admin::validate_bank_name(&snapshot, &self.new_bank.read(cx).value(), None) {
                Ok(name) => Some(name),
                Err(key) => {
                    errors.bank = Some(tr(key));
                    None
                }
            }
        } else {
            None
        };
        let bank_id = forms::selected_value(&self.bank, cx).flatten();
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            errors.name = Some(tr("admin.error.required"));
        }
        let account_type = forms::selected_value(&self.account_type, cx)
            .flatten()
            .and_then(|index| AccountType::ALL.get(index as usize).copied());
        if account_type.is_none() {
            errors.account_type = Some(tr("admin.error.required"));
        }
        let iban = admin::normalize_iban(&self.iban.read(cx).value());
        let currency = forms::selected_currency(&self.currency, cx);
        let rate_text = self.rate.read(cx).value();
        let rate = if rate_text.trim().is_empty() {
            Ok(Decimal::ZERO)
        } else {
            decimal::parse_percent_input(&rate_text)
                .map_err(|error| tr(error.i18n_key()))
                .and_then(|rate| {
                    if rate < Decimal::ZERO || rate > Decimal::ONE {
                        Err(tr("admin.error.rate"))
                    } else {
                        Ok(rate)
                    }
                })
                .map_err(|error| errors.rate = Some(error))
        };
        let opened_on = picked_date(&self.opened_on, cx);
        let closed_on = picked_date(&self.closed_on, cx);
        if let (Some(opened), Some(closed)) = (opened_on, closed_on)
            && opened > closed
        {
            errors.dates = Some(tr("admin.error.dates"));
        }

        let invalid = errors.owners.is_some()
            || errors.bank.is_some()
            || errors.name.is_some()
            || errors.account_type.is_some()
            || errors.rate.is_some()
            || errors.dates.is_some();
        self.errors = errors;
        cx.notify();
        let (Ok(owners), Ok(rate), Some(account_type), false) =
            (owners, rate, account_type, invalid)
        else {
            return;
        };

        let new_account = NewAccount {
            owners,
            bank_id,
            name,
            account_type,
            iban: (!iban.is_empty()).then_some(iban),
            currency,
            opened_on,
            closed_on,
            interest_rate: rate,
            blocked_until: picked_date(&self.blocked_until, cx),
        };
        let existing = self.existing.clone();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| {
                    let mut account = new_account;
                    // The new bank and the account in the same write: both or neither.
                    if let Some(bank_name) = &new_bank_name {
                        account.bank_id =
                            Some(paraige_store::banks::insert(conn, bank_name, None)?);
                    }
                    match existing {
                        Some(existing) => paraige_store::accounts::update(
                            conn,
                            &Account {
                                id: existing.id,
                                owners: account.owners,
                                bank_id: account.bank_id,
                                name: account.name,
                                account_type: account.account_type,
                                iban: account.iban,
                                currency: account.currency,
                                opened_on: account.opened_on,
                                closed_on: account.closed_on,
                                interest_rate: account.interest_rate,
                                blocked_until: account.blocked_until,
                                created_at: existing.created_at,
                            },
                        ),
                        None => paraige_store::accounts::insert(conn, &account).map(|_| ()),
                    }
                })
            },
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for AccountForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let errors = &self.errors;
        let is_card = forms::selected_value(&self.account_type, cx)
            .flatten()
            .and_then(|index| AccountType::ALL.get(index as usize))
            == Some(&AccountType::Card);

        let mut bank = v_flex()
            .gap_1()
            .child(Select::new(&self.bank).placeholder(tr("admin.no_bank")));
        if self.wants_new_bank(cx) {
            bank = bank.child(Input::new(&self.new_bank));
        }

        let name = self.name.read(cx).value();
        let owners = self.owners.read(cx).value(cx).unwrap_or_default();
        let mut name_field = v_flex().gap_1().child(Input::new(&self.name));
        if !name.trim().is_empty()
            && admin::similar_account_exists(
                &snapshot,
                &name,
                &owners,
                self.existing.as_ref().map(|account| account.id),
            )
        {
            name_field = name_field.child(note(cx, tr("admin.account_similar"), true));
        }

        let iban = admin::normalize_iban(&self.iban.read(cx).value());
        let mut iban_field = v_flex().gap_1().child(Input::new(&self.iban));
        if !iban.is_empty() && !admin::is_plausible_iban(&iban) {
            iban_field = iban_field.child(note(cx, tr("admin.iban_unusual"), true));
        }

        // Another currency for an account that has amounts already: they are not converted.
        let currency_changed = self.existing.as_ref().is_some_and(|existing| {
            forms::selected_currency(&self.currency, cx) != existing.currency
                && (!snapshot.balances_of(existing.id).is_empty()
                    || snapshot
                        .txs
                        .all()
                        .iter()
                        .any(|tx| tx.account_id == existing.id))
        });

        let date_field = |state: &Entity<DatePickerState>| {
            DatePicker::new(state)
                .cleanable(true)
                .placeholder(tr("transactions.pick_date"))
        };

        v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("admin.owners"),
                self.owners.clone(),
                errors.owners.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("admin.bank"),
                bank,
                errors.bank.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("admin.account_name"),
                name_field,
                errors.name.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("admin.account_type"),
                Select::new(&self.account_type),
                errors.account_type.as_ref(),
            ))
            .children(
                is_card
                    .then(|| crate::ui::help::deferred_card_note(cx, "form-card-help"))
                    .flatten(),
            )
            .child(forms::form_row(cx, tr("admin.iban"), iban_field, None))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().w(px(150.)).child(forms::form_row(
                        cx,
                        tr("admin.currency"),
                        Select::new(&self.currency),
                        None,
                    )))
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("admin.rate"),
                        Input::new(&self.rate),
                        errors.rate.as_ref(),
                    ))),
            )
            .children(currency_changed.then(|| note(cx, tr("admin.currency_change"), true)))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("admin.opened_on"),
                        date_field(&self.opened_on),
                        errors.dates.as_ref(),
                    )))
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("admin.closed_on"),
                        date_field(&self.closed_on),
                        None,
                    ))),
            )
            .child(forms::form_row(
                cx,
                tr("admin.blocked_until"),
                date_field(&self.blocked_until),
                None,
            ))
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

// ---------------------------------------------------------------------------------------------
// Category
// ---------------------------------------------------------------------------------------------

/// New category (`id: None`), or rename, see its transactions, delete or merge one.
pub struct CategoryForm {
    id: Option<CategoryId>,
    name: Entity<InputState>,
    /// Where the transactions go when deleting a used category (`None` = uncategorized).
    target: ChoiceSelect,
    error: Option<SharedString>,
}

impl CategoryForm {
    pub fn open(id: Option<CategoryId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let current = id
            .and_then(|id| snapshot.category(id))
            .map(|category| category.name.clone())
            .unwrap_or_default();
        let name = text_input(&current, "", window, cx);
        let targets: Vec<Choice> = forms::category_choices(&snapshot)
            .into_iter()
            .filter(|choice| id.is_none() || choice.value != id)
            .collect();
        let target = forms::choice_select(targets, Some(None), window, cx);
        let form = cx.new(|_| CategoryForm {
            id,
            name,
            target,
            error: None,
        });
        let title = if id.is_some() {
            tr("admin.category_edit")
        } else {
            tr("admin.category_new")
        };
        open_sheet(title, form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let name =
            match admin::validate_category_name(&snapshot, &self.name.read(cx).value(), self.id) {
                Ok(name) => name,
                Err(key) => {
                    self.error = Some(tr(key));
                    cx.notify();
                    return;
                }
            };
        let existing = self.id.and_then(|id| snapshot.category(id)).cloned();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match existing {
                    Some(mut category) => {
                        category.name = name;
                        paraige_store::categories::update(conn, &category)
                    }
                    None => paraige_store::categories::insert(conn, &name).map(|_| ()),
                })
            },
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }

    /// Deletes the category after confirmation; its transactions (and rules) go to the target.
    fn delete(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.id else {
            return;
        };
        let snapshot = app_state::data(cx).snapshot.clone();
        let usage = admin::category_usage(&snapshot, id);
        let target = if usage.is_unused() {
            None
        } else {
            forms::selected_value(&self.target, cx).flatten()
        };
        let message: SharedString = if usage.is_unused() {
            tr("admin.delete_message")
        } else {
            let target_name = target
                .and_then(|target| snapshot.category(target))
                .map_or_else(
                    || tr("category.none"),
                    |category| category.name.clone().into(),
                );
            rust_i18n::t!(
                "admin.category_merge_message",
                txs = usage.txs,
                target = target_name
            )
            .into_owned()
            .into()
        };
        feedback::confirm_dialog(
            window,
            cx,
            tr("admin.category_delete_title"),
            message,
            tr("admin.delete"),
            true,
            move |window, cx| {
                app_state::run_write_then(
                    cx,
                    tr("admin.delete_failed"),
                    move |db| {
                        db.write(|conn| {
                            paraige_store::categories::delete_with_reassign(conn, id, target)
                        })
                    },
                    |_, cx| feedback::notify_success(cx, tr("admin.deleted")),
                );
                window.close_sheet(cx);
            },
        );
    }
}

impl Render for CategoryForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().gap_4().child(forms::form_row(
            cx,
            tr("admin.category_name"),
            Input::new(&self.name),
            self.error.as_ref(),
        ));
        if let Some(id) = self.id {
            let usage = admin::category_usage(&app_state::data(cx).snapshot, id);
            body = body.child(
                Button::new("category-txs")
                    .label(tr("admin.see_txs"))
                    .ghost()
                    .small()
                    .on_click(move |_, window, cx| {
                        window.close_sheet(cx);
                        let filter = TxFilter {
                            category: CategoryFilter::Is(id),
                            ..TxFilter::default()
                        };
                        app_state::navigate_to(
                            crate::nav::Route::Transactions {
                                filter: Some(filter),
                            },
                            cx,
                        );
                    }),
            );
            let mut delete = v_flex()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().border);
            if usage.is_unused() {
                if usage.has_budget {
                    delete = delete.child(note(cx, tr("admin.category_budget_goes"), false));
                }
            } else {
                let used =
                    rust_i18n::t!("admin.category_used", txs = usage.txs, rules = usage.rules)
                        .into_owned();
                let target_is_none = forms::selected_value(&self.target, cx).flatten().is_none();
                let rules_note = if target_is_none && usage.rules > 0 {
                    tr("admin.category_rules_deleted")
                } else {
                    tr("admin.category_rules_follow")
                };
                delete = delete
                    .child(note(cx, used, false))
                    .child(forms::form_row(
                        cx,
                        tr("admin.category_reassign"),
                        Select::new(&self.target),
                        None,
                    ))
                    .child(note(cx, rules_note, true));
            }
            let label = if usage.is_unused() {
                tr("admin.delete")
            } else {
                tr("admin.category_merge")
            };
            delete = delete.child(
                h_flex().child(
                    Button::new("delete-category")
                        .label(label)
                        .danger()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                ),
            );
            body = body.child(delete);
        }
        body.child(forms::form_actions(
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

// ---------------------------------------------------------------------------------------------
// Budget
// ---------------------------------------------------------------------------------------------

/// New budget target (`category: None`: choose among the categories without one) or edit one.
pub struct BudgetForm {
    /// Fixed when editing.
    category: Option<CategoryId>,
    select: ChoiceSelect,
    amount: Entity<InputState>,
    category_error: Option<SharedString>,
    amount_error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl BudgetForm {
    pub fn open(category: Option<CategoryId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let choices: Vec<Choice> = snapshot
            .categories
            .iter()
            .filter(|candidate| {
                !snapshot
                    .budgets
                    .iter()
                    .any(|budget| budget.category_id == candidate.id)
            })
            .map(|candidate| Choice::new(candidate.name.clone(), Some(candidate.id)))
            .collect();
        let select = forms::choice_select(choices, None, window, cx);
        let current = category
            .and_then(|id| {
                snapshot
                    .budgets
                    .iter()
                    .find(|budget| budget.category_id == id)
            })
            .map(|budget| format::decimal(budget.monthly.to_decimal(), 2, locale))
            .unwrap_or_default();
        let amount = text_input(&current, "150", window, cx);
        let form = cx.new(|cx| BudgetForm {
            category,
            _subscriptions: vec![cx.observe(&select, |_, _, cx| cx.notify())],
            select,
            amount,
            category_error: None,
            amount_error: None,
        });
        let title = if category.is_some() {
            tr("admin.budget_edit")
        } else {
            tr("admin.budget_new")
        };
        open_sheet(title, form, window, cx);
    }

    fn chosen(&self, cx: &App) -> Option<CategoryId> {
        self.category
            .or_else(|| forms::selected_value(&self.select, cx).flatten())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let category = self.chosen(cx);
        self.category_error = category.is_none().then(|| tr("admin.error.required"));
        let amount = Money::parse_user_input(&self.amount.read(cx).value())
            .map_err(|error| tr(error.i18n_key()))
            .and_then(|amount| {
                if amount.is_positive() {
                    Ok(amount)
                } else {
                    Err(tr("admin.error.positive"))
                }
            });
        self.amount_error = amount.as_ref().err().cloned();
        cx.notify();
        let (Some(category), Ok(amount)) = (category, amount) else {
            return;
        };
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| db.write(|conn| paraige_store::budgets::upsert(conn, category, amount)),
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for BudgetForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let category_field = match self.category.and_then(|id| snapshot.category(id)) {
            Some(category) => div()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(category.name.clone())
                .into_any_element(),
            None => Select::new(&self.select)
                .placeholder(tr("transactions.choose_category"))
                .into_any_element(),
        };
        let mut amount = v_flex().gap_1().child(Input::new(&self.amount));
        if let Some(category) = self.chosen(cx) {
            let average = budgets::average_monthly_spend(
                &snapshot,
                category,
                12,
                paraige_core::dates::today(),
            );
            let hint = rust_i18n::t!(
                "admin.budget_average",
                amount = format::money(average, locale(cx))
            )
            .into_owned();
            amount = amount.child(note(cx, hint, false));
        }
        v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("transactions.category"),
                category_field,
                self.category_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("admin.budget_monthly"),
                amount,
                self.amount_error.as_ref(),
            ))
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

// ---------------------------------------------------------------------------------------------
// Asset
// ---------------------------------------------------------------------------------------------

/// New asset (`existing: None`) or edit one. Gold and silver: a product of the gold.fr catalog
/// (its slug is the code); other types: a code checked by type. Price source, its code, fine
/// weight of gold and silver, and "Tester" (RUST/17).
pub struct AssetForm {
    existing: Option<Asset>,
    asset_type: ChoiceSelect,
    code: Entity<InputState>,
    gold: ChoiceSelect,
    silver: ChoiceSelect,
    label: Entity<InputState>,
    /// None: the default source of the type.
    source: Option<PriceSource>,
    source_code: Entity<InputState>,
    fine_weight: Entity<InputState>,
    /// The account holding the asset (RUST/33): "None" first, then the accounts.
    account: ChoiceSelect,
    code_error: Option<SharedString>,
    label_error: Option<SharedString>,
    weight_error: Option<SharedString>,
    /// Result of "Tester": the price found, or the error.
    test_result: Option<Result<SharedString, SharedString>>,
    testing: bool,
    /// Lua scripts installed (bundled and the user's), read when the form opens.
    scripts: Vec<ScriptInfo>,
    /// External programs declared in `local.json`.
    commands: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

impl AssetForm {
    pub fn open(id: Option<AssetId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let existing = id.and_then(|id| snapshot.asset(id)).cloned();
        let type_index = existing.as_ref().map_or(1, |asset| {
            AssetType::ALL
                .iter()
                .position(|candidate| *candidate == asset.asset_type)
                .unwrap_or(0)
        });
        let type_choices: Vec<Choice> = AssetType::ALL
            .iter()
            .enumerate()
            .map(|(index, asset_type)| Choice::new(tr(asset_type.i18n_key()), Some(index as i64)))
            .collect();
        let asset_type =
            forms::choice_select(type_choices, Some(Some(type_index as i64)), window, cx);
        let catalog_select = |items: &[CatalogItem], window: &mut Window, cx: &mut App| {
            let selected = existing.as_ref().and_then(|asset| {
                items
                    .iter()
                    .position(|item| item.slug == asset.code)
                    .map(|index| Some(index as i64))
            });
            let choices = items
                .iter()
                .enumerate()
                .map(|(index, item)| Choice::new(item.label, Some(index as i64)))
                .collect();
            forms::choice_select(choices, selected, window, cx)
        };
        let gold = catalog_select(GOLD_CATALOG, window, cx);
        let silver = catalog_select(SILVER_CATALOG, window, cx);
        let code = text_input(
            existing.as_ref().map_or("", |asset| &asset.code),
            "",
            window,
            cx,
        );
        let label = text_input(
            existing.as_ref().map_or("", |asset| &asset.label),
            "",
            window,
            cx,
        );
        let source = existing.as_ref().map(|asset| asset.price_source.clone());
        let source_code = text_input(
            existing
                .as_ref()
                .and_then(|asset| asset.source_code.as_deref())
                .unwrap_or(""),
            &tr("asset.source_code_placeholder"),
            window,
            cx,
        );
        let fine_weight = text_input(
            &existing
                .as_ref()
                .and_then(|asset| asset.fine_weight_g)
                .map(|grams| format::decimal(grams, 4, locale(cx)))
                .unwrap_or_default(),
            "",
            window,
            cx,
        );
        let mut account_choices = vec![Choice::new(tr("asset.no_account"), None)];
        account_choices.extend(forms::account_choices(
            &snapshot,
            dates::today(),
            locale(cx),
        ));
        let account = forms::choice_select(
            account_choices,
            Some(existing.as_ref().and_then(|asset| asset.account_id)),
            window,
            cx,
        );
        let scripts = paraige_fetch::script::list(price_fetcher::scripts_dir().as_deref());
        let commands = price_fetcher::load_local(cx).commands.into_keys().collect();
        let form = cx.new(|cx| AssetForm {
            _subscriptions: vec![
                cx.observe(&asset_type, |_, _, cx| cx.notify()),
                cx.observe(&gold, |_, _, cx| cx.notify()),
                cx.observe(&silver, |_, _, cx| cx.notify()),
                cx.observe(&account, |_, _, cx| cx.notify()),
            ],
            existing,
            asset_type,
            code,
            gold,
            silver,
            label,
            source,
            source_code,
            fine_weight,
            account,
            code_error: None,
            label_error: None,
            weight_error: None,
            test_result: None,
            testing: false,
            scripts,
            commands,
        });
        let title = if id.is_some() {
            tr("asset.edit")
        } else {
            tr("asset.new")
        };
        open_sheet(title, form, window, cx);
    }

    fn chosen_type(&self, cx: &App) -> AssetType {
        forms::selected_value(&self.asset_type, cx)
            .flatten()
            .and_then(|index| AssetType::ALL.get(index as usize).copied())
            .unwrap_or(AssetType::Etf)
    }

    /// Sources offered for a type: the built-in ones, the scripts that handle this type, the
    /// programs, then "Manuel". The source saved on the asset is always offered.
    fn offered_sources(&self, asset_type: AssetType) -> Vec<PriceSource> {
        let mut offered: Vec<PriceSource> = PriceSource::for_type(asset_type)
            .into_iter()
            .filter(|source| *source != PriceSource::Manual)
            .collect();
        offered.extend(
            self.scripts
                .iter()
                .filter(|script| script.error.is_none() && script.types.contains(&asset_type))
                .map(|script| PriceSource::Script(script.name.clone())),
        );
        offered.extend(self.commands.iter().cloned().map(PriceSource::Command));
        offered.push(PriceSource::Manual);
        if let Some(existing) = &self.existing
            && existing.asset_type == asset_type
            && !offered.contains(&existing.price_source)
        {
            offered.insert(0, existing.price_source.clone());
        }
        offered
    }

    /// The source chosen, if offered for the type, else the default one.
    fn chosen_source(&self, asset_type: AssetType) -> PriceSource {
        let offered = self.offered_sources(asset_type);
        match &self.source {
            Some(source) if offered.contains(source) => source.clone(),
            _ => offered[0].clone(),
        }
    }

    /// The fine weight typed (empty: None, from the catalog). Err: unreadable.
    fn typed_fine_weight(&self, cx: &App) -> Result<Option<Decimal>, SharedString> {
        let text = self.fine_weight.read(cx).value().trim().to_string();
        if text.is_empty() {
            return Ok(None);
        }
        match decimal::parse_user_input(&text) {
            Ok(grams) if grams > Decimal::ZERO => Ok(Some(grams)),
            _ => Err(tr("asset.error.fine_weight")),
        }
    }

    /// Fetches the price with the current choices, without saving ("Tester").
    fn test(&mut self, cx: &mut Context<Self>) {
        let asset_type = self.chosen_type(cx);
        let source = self.chosen_source(asset_type);
        let catalog_item = self.catalog_item(asset_type, cx);
        let typed_code = self.source_code.read(cx).value().trim().to_string();
        let code = if !typed_code.is_empty() {
            typed_code
        } else if let Some(item) = catalog_item {
            item.slug.to_string()
        } else {
            assets_admin::normalize_asset_code(asset_type, &self.code.read(cx).value())
                .unwrap_or_default()
        };
        let fine_weight_g = self
            .typed_fine_weight(cx)
            .ok()
            .flatten()
            .or(catalog_item.map(|item| item.fine_weight_g()));
        let today = dates::today();
        let label = self.label.read(cx).value().trim().to_string();
        let job = FetchJob {
            asset_id: self.existing.as_ref().map_or(0, |asset| asset.id),
            source,
            code,
            label,
            asset_type,
            fine_weight_g,
            from: today,
            to: today,
        };
        self.testing = true;
        self.test_result = None;
        cx.notify();
        let form = cx.entity().downgrade();
        let locale = locale(cx);
        price_fetcher::test_source(cx, job, move |result, cx| {
            let result = result
                .map(|(date, price)| {
                    SharedString::from(format!(
                        "{} — {}",
                        format::date(date, locale),
                        format::price(price, 4, locale)
                    ))
                })
                .map_err(SharedString::from);
            form.update(cx, |form, cx| {
                form.testing = false;
                form.test_result = Some(result);
                cx.notify();
            })
            .ok();
        });
    }

    /// The catalog product chosen, for gold and silver.
    fn catalog_item(&self, asset_type: AssetType, cx: &App) -> Option<CatalogItem> {
        let select = match asset_type {
            AssetType::Gold => &self.gold,
            AssetType::Silver => &self.silver,
            _ => return None,
        };
        let index = forms::selected_value(select, cx).flatten()?;
        assets_admin::catalog(asset_type)
            .get(index as usize)
            .copied()
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let asset_type = self.chosen_type(cx);
        let catalog_item = self.catalog_item(asset_type, cx);
        let code = if assets_admin::catalog(asset_type).is_empty() {
            assets_admin::normalize_asset_code(asset_type, &self.code.read(cx).value())
        } else {
            catalog_item
                .map(|item| item.slug.to_string())
                .ok_or("admin.error.required")
        };
        let code = code.map_err(tr).and_then(|code| {
            if assets_admin::code_taken(
                &snapshot,
                asset_type,
                &code,
                self.existing.as_ref().map(|asset| asset.id),
            ) {
                Err(tr("asset.error.code_taken"))
            } else {
                Ok(code)
            }
        });
        // An empty label takes the catalog product's name.
        let typed = self.label.read(cx).value().trim().to_string();
        let label = if !typed.is_empty() {
            Some(typed)
        } else {
            catalog_item.map(|item| item.label.to_string())
        };
        let fine_weight = self.typed_fine_weight(cx);
        self.code_error = code.as_ref().err().cloned();
        self.label_error = label.is_none().then(|| tr("admin.error.required"));
        self.weight_error = fine_weight.as_ref().err().cloned();
        cx.notify();
        let (Ok(code), Some(label), Ok(fine_weight)) = (code, label, fine_weight) else {
            return;
        };
        let source_code = self.source_code.read(cx).value().trim().to_string();
        let price_source = self.chosen_source(asset_type);
        let metal = matches!(asset_type, AssetType::Gold | AssetType::Silver);
        // A house, a car, a watch is held outside any account.
        let account_id = forms::selected_value(&self.account, cx)
            .flatten()
            .filter(|_| asset_type.can_be_in_account());
        let new_asset = NewAsset {
            code,
            label,
            asset_type,
            // No longer edited: kept as it is (and empty for a new asset).
            image_url: self
                .existing
                .as_ref()
                .and_then(|asset| asset.image_url.clone()),
            source_code: (!source_code.is_empty() && price_source != PriceSource::Manual)
                .then_some(source_code),
            price_source,
            fine_weight_g: fine_weight.filter(|_| metal),
            account_id,
        };
        let existing = self.existing.clone();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match existing {
                    Some(existing) => paraige_store::assets::update(
                        conn,
                        &Asset {
                            id: existing.id,
                            code: new_asset.code,
                            label: new_asset.label,
                            asset_type: new_asset.asset_type,
                            image_url: new_asset.image_url,
                            price_source: new_asset.price_source,
                            source_code: new_asset.source_code,
                            fine_weight_g: new_asset.fine_weight_g,
                            account_id: new_asset.account_id,
                            created_at: existing.created_at,
                        },
                    ),
                    None => paraige_store::assets::insert(conn, &new_asset).map(|_| ()),
                })
            },
            |_, cx| feedback::notify_success(cx, tr("admin.saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for AssetForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let asset_type = self.chosen_type(cx);
        let code_field = match asset_type {
            AssetType::Gold => Select::new(&self.gold)
                .placeholder(tr("asset.choose_product"))
                .into_any_element(),
            AssetType::Silver => Select::new(&self.silver)
                .placeholder(tr("asset.choose_product"))
                .into_any_element(),
            _ => Input::new(&self.code).into_any_element(),
        };
        let help = format!("asset.code_help.{}", asset_type.code());
        let label_placeholder = self
            .catalog_item(asset_type, cx)
            .map(|item| item.label.to_string());
        let mut label = v_flex().gap_1().child(Input::new(&self.label));
        if let Some(placeholder) = label_placeholder {
            label = label.child(note(
                cx,
                rust_i18n::t!("asset.label_default", label = placeholder).into_owned(),
                false,
            ));
        }
        let mut body = v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("admin.account_type"),
                Select::new(&self.asset_type),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("asset.code"),
                v_flex()
                    .gap_1()
                    .child(code_field)
                    .child(note(cx, tr(&help), false)),
                self.code_error.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("asset.label"),
                label,
                self.label_error.as_ref(),
            ));
        body = body.child(self.render_source(asset_type, cx));
        if asset_type.can_be_in_account() {
            body = body.child(forms::form_row(
                cx,
                tr("asset.account"),
                v_flex()
                    .gap_1()
                    .child(Select::new(&self.account))
                    .child(note(cx, tr("asset.account_help"), false)),
                None,
            ));
        }
        body.child(forms::form_actions(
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

impl AssetForm {
    /// "Source du cours": choice, code for the source, fine weight, "Tester".
    fn render_source(&self, asset_type: AssetType, cx: &mut Context<Self>) -> Div {
        let source = self.chosen_source(asset_type);
        let choices = self
            .offered_sources(asset_type)
            .into_iter()
            .map(|source| {
                let label = SharedString::from(price_fetcher::source_label(&source));
                (source, label)
            })
            .collect();
        let form = cx.entity().downgrade();
        let picker = filters::segmented(
            "asset-source",
            choices,
            source.clone(),
            move |source: &PriceSource, _, cx| {
                let source = source.clone();
                form.update(cx, |form, cx| {
                    form.source = Some(source);
                    form.test_result = None;
                    cx.notify();
                })
                .ok();
            },
        );
        let help: SharedString = match &source {
            PriceSource::Script(name) => self
                .scripts
                .iter()
                .find(|script| script.name == *name)
                .map(|script| script.help_in(locale(cx).code()).to_string())
                .filter(|help| !help.is_empty())
                .map_or_else(|| tr("asset.source_help.script"), SharedString::from),
            PriceSource::Command(_) => tr("asset.source_help.command"),
            other => tr(&format!("asset.source_help.{}", other.code())),
        };
        let column = v_flex().gap_1().child(picker).child(note(cx, help, false));
        let mut section =
            v_flex()
                .gap_4()
                .child(forms::form_row(cx, tr("asset.price_source"), column, None));
        if source == PriceSource::Manual {
            return section;
        }
        if source != PriceSource::MetalSpot {
            section = section.child(forms::form_row(
                cx,
                tr("asset.source_code"),
                Input::new(&self.source_code),
                None,
            ));
        }
        if matches!(asset_type, AssetType::Gold | AssetType::Silver) {
            let catalog = self
                .catalog_item(asset_type, cx)
                .map(|item| format::decimal(item.fine_weight_g(), 3, locale(cx)));
            let mut weight = v_flex().gap_1().child(Input::new(&self.fine_weight));
            if let Some(grams) = catalog {
                weight = weight.child(note(
                    cx,
                    rust_i18n::t!("asset.fine_weight_default", grams = grams).into_owned(),
                    false,
                ));
            }
            section = section.child(forms::form_row(
                cx,
                tr("asset.fine_weight"),
                weight,
                self.weight_error.as_ref(),
            ));
        }
        if source.is_automatic() {
            let mut test = h_flex().gap_3().child(
                Button::new("test-source")
                    .label(tr("asset.test_source"))
                    .small()
                    .loading(self.testing)
                    .disabled(self.testing)
                    .on_click(cx.listener(|this, _, _, cx| this.test(cx))),
            );
            if let Some(result) = &self.test_result {
                let (text, color) = match result {
                    Ok(text) => (text.clone(), cx.theme().success),
                    Err(text) => (text.clone(), cx.theme().danger),
                };
                test = test.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(color)
                        .child(text),
                );
            }
            section = section.child(test);
        }
        section
    }
}

// ---------------------------------------------------------------------------------------------
// Trade
// ---------------------------------------------------------------------------------------------

/// A purchase or a sale of an asset, with its owners and their shares.
pub struct TradeForm {
    asset_id: AssetId,
    owners: Entity<OwnershipEditor>,
    side: ChoiceSelect,
    date: Entity<DatePickerState>,
    quantity: Entity<InputState>,
    price: Entity<InputState>,
    /// Of the price and the fees.
    currency: ChoiceSelect,
    fees: Entity<InputState>,
    errors: TradeErrors,
    /// Re-renders when the side or the currency changes.
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
struct TradeErrors {
    owners: Option<SharedString>,
    date: Option<SharedString>,
    quantity: Option<SharedString>,
    price: Option<SharedString>,
    fees: Option<SharedString>,
    /// Sale above what is held, etc.
    trade: Option<SharedString>,
}

impl TradeForm {
    /// `owner`: the owner filtered on the asset page (at 100 %); otherwise the current
    /// holders in equal parts.
    pub fn open(asset_id: AssetId, owner: Option<OwnerId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let initial: Vec<OwnerShare> = match owner {
            Some(owner) => sole_owner(owner),
            None => {
                let current: Vec<OwnerId> =
                    assets_admin::holders(&snapshot, asset_id, paraige_core::dates::today())
                        .into_iter()
                        .filter(|holder| !holder.quantity.is_zero())
                        .map(|holder| holder.owner_id)
                        .collect();
                if current.is_empty() {
                    snapshot
                        .owners
                        .first()
                        .map(|owner| sole_owner(owner.id))
                        .unwrap_or_default()
                } else {
                    current
                        .iter()
                        .zip(paraige_core::ownership::Share::split_equally(current.len()))
                        .map(|(&owner_id, share)| OwnerShare { owner_id, share })
                        .collect()
                }
            }
        };
        let owners = cx.new(|cx| OwnershipEditor::new(&initial, window, cx));
        let sides: Vec<Choice> = TradeSide::ALL
            .iter()
            .enumerate()
            .map(|(index, side)| Choice::new(tr(side.i18n_key()), Some(index as i64)))
            .collect();
        let side = forms::choice_select(sides, Some(Some(0)), window, cx);
        let date = date_input(Some(paraige_core::dates::today()), window, cx);
        let quantity = text_input("", "1", window, cx);
        let price = text_input("", format::amount_example(locale(cx)), window, cx);
        let currency = forms::currency_select(
            &assets_admin::usual_currency(&snapshot, asset_id),
            window,
            cx,
        );
        let fees = text_input("", "0", window, cx);
        let form = cx.new(|cx| {
            // The side (a dividend has only an amount) and the currency (in the fees' label)
            // change the form.
            let subscriptions = [&side, &currency]
                .into_iter()
                .map(|select| {
                    cx.subscribe(
                        select,
                        |_, _, _: &gpui_kit::component::select::SelectEvent<Vec<Choice>>, cx| {
                            cx.notify()
                        },
                    )
                })
                .collect();
            TradeForm {
                asset_id,
                owners,
                side,
                date,
                quantity,
                price,
                currency,
                fees,
                errors: TradeErrors::default(),
                _subscriptions: subscriptions,
            }
        });
        open_sheet(tr("asset.trade_new"), form, window, cx);
    }

    fn side(&self, cx: &App) -> TradeSide {
        forms::selected_value(&self.side, cx)
            .flatten()
            .and_then(|index| TradeSide::ALL.get(index as usize).copied())
            .unwrap_or(TradeSide::Buy)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut errors = TradeErrors::default();
        let owners = self
            .owners
            .read(cx)
            .value(cx)
            .map_err(|error| errors.owners = Some(error));
        let side = self.side(cx);
        let date = picked_date(&self.date, cx);
        if date.is_none() {
            errors.date = Some(tr("admin.error.date_required"));
        }
        // A dividend is stored as 1 × its gross amount.
        let quantity = if side == TradeSide::Dividend {
            Ok(Decimal::ONE)
        } else {
            decimal::parse_user_input(&self.quantity.read(cx).value())
                .map_err(|error| errors.quantity = Some(tr(error.i18n_key())))
        };
        let price = decimal::parse_user_input(&self.price.read(cx).value())
            .map_err(|error| errors.price = Some(tr(error.i18n_key())));
        let fees_text = self.fees.read(cx).value();
        let fees = if fees_text.trim().is_empty() {
            Ok(Money::ZERO)
        } else {
            Money::parse_user_input(&fees_text)
                .map_err(|error| errors.fees = Some(tr(error.i18n_key())))
        };
        let trade = match (owners, date, quantity, price, fees) {
            (Ok(owners), Some(date), Ok(quantity), Ok(price), Ok(fees)) => {
                let trade = NewTrade {
                    owners,
                    asset_id: self.asset_id,
                    date,
                    side,
                    quantity,
                    price,
                    currency: forms::selected_currency(&self.currency, cx),
                    fees,
                };
                match assets_admin::validate_trade(&snapshot, &trade) {
                    Some(key) => {
                        errors.trade = Some(tr(key));
                        None
                    }
                    None => Some(trade),
                }
            }
            _ => None,
        };
        self.errors = errors;
        cx.notify();
        let Some(trade) = trade else {
            return;
        };
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| db.write(|conn| paraige_store::trades::insert(conn, &trade).map(|_| ())),
            |_, cx| feedback::notify_success(cx, tr("asset.trade_saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for TradeForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dividend = self.side(cx) == TradeSide::Dividend;
        // "Frais ($)": in the currency chosen beside, not always the euro.
        let fees_label: SharedString = rust_i18n::t!(
            "asset.fees_input",
            currency = format::currency_label(&forms::selected_currency(&self.currency, cx))
        )
        .into_owned()
        .into();
        let errors = &self.errors;
        let mut body = v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("admin.owners"),
                self.owners.clone(),
                errors.owners.as_ref(),
            ))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("asset.side"),
                        Select::new(&self.side),
                        None,
                    )))
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr("admin.date"),
                        DatePicker::new(&self.date),
                        errors.date.as_ref(),
                    ))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .children((!dividend).then(|| {
                        div().flex_1().child(forms::form_row(
                            cx,
                            tr("asset.quantity"),
                            Input::new(&self.quantity),
                            errors.quantity.as_ref(),
                        ))
                    }))
                    .child(div().flex_1().child(forms::form_row(
                        cx,
                        tr(if dividend {
                            "asset.dividend_amount"
                        } else {
                            "asset.unit_price"
                        }),
                        Input::new(&self.price),
                        errors.price.as_ref(),
                    )))
                    .child(div().w(px(130.)).child(forms::form_row(
                        cx,
                        tr("admin.currency"),
                        Select::new(&self.currency),
                        None,
                    )))
                    .child(div().w(px(110.)).child(forms::form_row(
                        cx,
                        if dividend {
                            tr("asset.dividend_withheld")
                        } else {
                            fees_label.clone()
                        },
                        Input::new(&self.fees),
                        errors.fees.as_ref(),
                    ))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(if dividend {
                        "asset.dividend_help"
                    } else {
                        "asset.fees_help"
                    })),
            );
        if let Some(error) = &errors.trade {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        body.child(forms::form_actions(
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
