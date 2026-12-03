//! Forms of the loans (RUST/16): loan, payment, payments from the linked account's
//! transactions, missing past installments.

use std::collections::BTreeSet;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::analytics::loans;
use paraige_core::ids::{LoanId, TxId};
use paraige_core::model::{Loan, LoanPayment, NewLoan, NewLoanPayment};
use paraige_core::ownership::{OwnerShare, sole_owner};
use paraige_core::{Decimal, Money, dates, decimal, format};

use crate::app_state;
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::{date_input, note, open_sheet, picked_date, text_input};
use crate::ui::forms::{self, Choice, ChoiceSelect, OwnershipEditor};
use crate::ui::{feedback, locale};

/// Highest yearly rate accepted (30 %).
const MAX_RATE_PERCENT: i64 = 30;

fn save_cancel(save: Button) -> gpui_kit::Div {
    forms::form_actions(
        save,
        Button::new("cancel")
            .label(tr("common.cancel"))
            .ghost()
            .on_click(|_, window, cx| window.close_sheet(cx)),
    )
}

// ---------------------------------------------------------------------------------------------
// Loan
// ---------------------------------------------------------------------------------------------

/// New loan (`existing: None`) or edit one. The lender can be created in the same write.
pub struct LoanForm {
    existing: Option<Loan>,
    owners: Entity<OwnershipEditor>,
    lender: ChoiceSelect,
    new_lender: Entity<InputState>,
    account: ChoiceSelect,
    name: Entity<InputState>,
    principal: Entity<InputState>,
    currency: Entity<InputState>,
    rate: Entity<InputState>,
    term: Entity<InputState>,
    start: Entity<DatePickerState>,
    errors: LoanErrors,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
struct LoanErrors {
    owners: Option<SharedString>,
    lender: Option<SharedString>,
    name: Option<SharedString>,
    principal: Option<SharedString>,
    currency: Option<SharedString>,
    rate: Option<SharedString>,
    term: Option<SharedString>,
    start: Option<SharedString>,
}

impl LoanForm {
    pub fn open(id: Option<LoanId>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let existing = id
            .and_then(|id| snapshot.loans.iter().find(|loan| loan.id == id))
            .cloned();
        let initial: Vec<OwnerShare> = match &existing {
            Some(loan) => loan.owners.clone(),
            None => snapshot
                .owners
                .first()
                .map(|owner| sole_owner(owner.id))
                .unwrap_or_default(),
        };
        let owners = cx.new(|cx| OwnershipEditor::new(&initial, window, cx));
        let lender = forms::choice_select(
            forms::bank_choices(&snapshot),
            existing
                .as_ref()
                .and_then(|loan| loan.lender_bank_id)
                .map(Some),
            window,
            cx,
        );
        let account = forms::choice_select(
            forms::account_choices(&snapshot, dates::today(), locale),
            existing
                .as_ref()
                .and_then(|loan| loan.linked_account_id)
                .map(Some),
            window,
            cx,
        );
        let amount_text = |money: Money| format::decimal(money.to_decimal(), 2, locale);
        let new_lender = text_input("", "", window, cx);
        let name = text_input(
            existing.as_ref().map_or("", |loan| &loan.name),
            "",
            window,
            cx,
        );
        let principal = text_input(
            &existing
                .as_ref()
                .map_or(String::new(), |loan| amount_text(loan.principal)),
            "200 000",
            window,
            cx,
        );
        let currency = text_input(
            existing.as_ref().map_or("EUR", |loan| &loan.currency),
            "EUR",
            window,
            cx,
        );
        let rate = text_input(
            &existing.as_ref().map_or(String::new(), |loan| {
                format::decimal(loan.annual_rate * Decimal::ONE_HUNDRED, 3, locale)
            }),
            "1,45",
            window,
            cx,
        );
        let term = text_input(
            &existing
                .as_ref()
                .map_or(String::new(), |loan| loan.term_months.to_string()),
            "240",
            window,
            cx,
        );
        let start = date_input(existing.as_ref().map(|loan| loan.start_date), window, cx);
        let form = cx.new(|cx| LoanForm {
            _subscriptions: vec![cx.observe(&lender, |_, _, cx| cx.notify())],
            existing,
            owners,
            lender,
            new_lender,
            account,
            name,
            principal,
            currency,
            rate,
            term,
            start,
            errors: LoanErrors::default(),
        });
        let title = if id.is_some() {
            tr("loans.edit")
        } else {
            tr("loans.new")
        };
        open_sheet(title, form, window, cx);
    }

    fn wants_new_lender(&self, cx: &App) -> bool {
        forms::selected_value(&self.lender, cx) == Some(None)
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut errors = LoanErrors::default();
        let owners = self
            .owners
            .read(cx)
            .value(cx)
            .map_err(|error| errors.owners = Some(error));
        let new_lender = if self.wants_new_lender(cx) {
            paraige_core::admin::validate_bank_name(
                &snapshot,
                &self.new_lender.read(cx).value(),
                None,
            )
            .map(Some)
            .map_err(|key| errors.lender = Some(tr(key)))
        } else {
            Ok(None)
        };
        let lender_id = forms::selected_value(&self.lender, cx).flatten();
        let account_id = forms::selected_value(&self.account, cx).flatten();
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            errors.name = Some(tr("admin.error.required"));
        }
        let principal = Money::parse_user_input(&self.principal.read(cx).value())
            .map_err(|error| tr(error.i18n_key()))
            .and_then(|amount| {
                if amount.is_positive() {
                    Ok(amount)
                } else {
                    Err(tr("admin.error.positive"))
                }
            })
            .map_err(|error| errors.principal = Some(error));
        let currency = paraige_core::admin::validate_currency(&self.currency.read(cx).value())
            .map_err(|key| errors.currency = Some(tr(key)));
        let rate_text = self.rate.read(cx).value();
        let rate = if rate_text.trim().is_empty() {
            Ok(Decimal::ZERO)
        } else {
            decimal::parse_percent_input(&rate_text)
                .map_err(|error| tr(error.i18n_key()))
                .and_then(|rate| {
                    let max = Decimal::new(MAX_RATE_PERCENT, 2);
                    if rate < Decimal::ZERO || rate > max {
                        Err(tr("loans.error.rate"))
                    } else {
                        Ok(rate)
                    }
                })
                .map_err(|error| errors.rate = Some(error))
        };
        let term = self
            .term
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|months| (1..=600).contains(months))
            .ok_or_else(|| errors.term = Some(tr("loans.error.term")));
        let start = picked_date(&self.start, cx).ok_or_else(|| {
            errors.start = Some(tr("admin.error.date_required"));
        });
        self.errors = errors;
        cx.notify();
        let (
            Ok(owners),
            Ok(new_lender),
            Ok(principal),
            Ok(currency),
            Ok(rate),
            Ok(term),
            Ok(start),
        ) = (owners, new_lender, principal, currency, rate, term, start)
        else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let new_loan = NewLoan {
            owners,
            linked_account_id: account_id,
            lender_bank_id: lender_id,
            name,
            principal,
            currency,
            annual_rate: rate,
            start_date: start,
            term_months: term,
        };
        let existing = self.existing.clone();
        let creating = existing.is_none();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| {
                    let mut loan = new_loan;
                    if let Some(name) = &new_lender {
                        loan.lender_bank_id = Some(paraige_store::banks::insert(conn, name, None)?);
                    }
                    match existing {
                        Some(existing) => {
                            paraige_store::loans::update(
                                conn,
                                &Loan {
                                    id: existing.id,
                                    owners: loan.owners,
                                    linked_account_id: loan.linked_account_id,
                                    lender_bank_id: loan.lender_bank_id,
                                    name: loan.name,
                                    principal: loan.principal,
                                    currency: loan.currency,
                                    annual_rate: loan.annual_rate,
                                    start_date: loan.start_date,
                                    term_months: loan.term_months,
                                    created_at: existing.created_at,
                                },
                            )?;
                            Ok(existing.id)
                        }
                        None => paraige_store::loans::insert(conn, &loan),
                    }
                })
            },
            move |id, cx| {
                feedback::notify_success(cx, tr("admin.saved"));
                // After a creation: its page, to record the payments.
                if creating {
                    app_state::navigate_to(Route::AdminLoanDetail { id }, cx);
                }
            },
        );
        window.close_sheet(cx);
    }
}

impl Render for LoanForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let errors = &self.errors;
        let mut lender = v_flex()
            .gap_1()
            .child(Select::new(&self.lender).placeholder(tr("loans.no_lender")));
        if self.wants_new_lender(cx) {
            lender = lender.child(Input::new(&self.new_lender));
        }
        let term_months = self.term.read(cx).value().trim().parse::<u32>().ok();
        let term_help = match term_months {
            Some(months) if months > 0 => rust_i18n::t!(
                "loans.term_years",
                months = months,
                years = format::decimal(Decimal::from(months) / Decimal::from(12), 1, locale(cx))
            )
            .into_owned(),
            _ => tr("loans.term_help").to_string(),
        };
        let field = |content: gpui_kit::AnyElement| div().flex_1().child(content);
        v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("loans.borrowers"),
                self.owners.clone(),
                errors.owners.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("loans.name"),
                Input::new(&self.name),
                errors.name.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("loans.lender"),
                lender,
                errors.lender.as_ref(),
            ))
            .child(forms::form_row(
                cx,
                tr("loans.linked_account"),
                v_flex()
                    .gap_1()
                    .child(Select::new(&self.account).placeholder(tr("loans.no_account")))
                    .child(note(cx, tr("loans.linked_account_help"), false)),
                None,
            ))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(field(
                        forms::form_row(
                            cx,
                            tr("loans.principal"),
                            Input::new(&self.principal),
                            errors.principal.as_ref(),
                        )
                        .into_any_element(),
                    ))
                    .child(div().w(px(90.)).child(forms::form_row(
                        cx,
                        tr("admin.currency"),
                        Input::new(&self.currency),
                        errors.currency.as_ref(),
                    ))),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(field(
                        forms::form_row(
                            cx,
                            tr("loans.rate"),
                            Input::new(&self.rate),
                            errors.rate.as_ref(),
                        )
                        .into_any_element(),
                    ))
                    .child(field(
                        forms::form_row(
                            cx,
                            tr("loans.term"),
                            v_flex()
                                .gap_1()
                                .child(Input::new(&self.term))
                                .child(note(cx, term_help, false)),
                            errors.term.as_ref(),
                        )
                        .into_any_element(),
                    )),
            )
            .child(forms::form_row(
                cx,
                tr("loans.start"),
                v_flex()
                    .gap_1()
                    .child(DatePicker::new(&self.start).placeholder(tr("transactions.pick_date")))
                    .child(note(cx, tr("loans.start_help"), false)),
                errors.start.as_ref(),
            ))
            .child(save_cancel(
                Button::new("save")
                    .label(tr("common.save"))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ))
    }
}

// ---------------------------------------------------------------------------------------------
// Payment
// ---------------------------------------------------------------------------------------------

/// Add (`editing: None`) or edit a payment. Choosing a transaction fills date and amount.
pub struct PaymentForm {
    loan: Loan,
    editing: Option<LoanPayment>,
    date: Entity<DatePickerState>,
    amount: Entity<InputState>,
    note: Entity<InputState>,
    tx: ChoiceSelect,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl PaymentForm {
    pub fn open(loan: Loan, editing: Option<LoanPayment>, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let today = dates::today();
        // Suggested transactions, plus the one already linked when editing.
        let mut ids = loans::payment_candidates(&snapshot, &loan, today);
        if let Some(linked) = editing.as_ref().and_then(|payment| payment.tx_id) {
            ids.insert(0, linked);
        }
        let mut choices = vec![Choice::new(tr("loans.payments.no_tx"), None)];
        choices.extend(ids.iter().filter_map(|id| {
            let tx = snapshot.txs.get(*id)?;
            Some(Choice::new(
                format!(
                    "{} · {} · {}",
                    format::date(tx.booking_date, locale),
                    tx.description,
                    format::money(tx.amount, locale)
                ),
                Some(tx.id),
            ))
        }));
        let tx = forms::choice_select(
            choices,
            Some(editing.as_ref().and_then(|payment| payment.tx_id)),
            window,
            cx,
        );
        let amount_value = editing.as_ref().map_or_else(
            || loans::monthly_payment_of(&loan),
            |payment| payment.amount,
        );
        let date = date_input(
            Some(editing.as_ref().map_or(today, |payment| payment.date)),
            window,
            cx,
        );
        let amount = text_input(
            &format::decimal(amount_value.to_decimal(), 2, locale),
            "",
            window,
            cx,
        );
        let note_input = text_input(
            editing
                .as_ref()
                .and_then(|payment| payment.note.as_deref())
                .unwrap_or(""),
            "",
            window,
            cx,
        );
        let title = if editing.is_some() {
            tr("loans.payments.edit")
        } else {
            tr("loans.payments.new")
        };
        let form = cx.new(|cx| {
            let mut subscriptions =
                vec![cx.subscribe(&date, |_, _, _: &DatePickerEvent, cx| cx.notify())];
            // A chosen transaction fills date and amount.
            subscriptions.push(cx.subscribe_in(
                &tx,
                window,
                |this: &mut PaymentForm, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                    let SelectEvent::Confirm(value) = event;
                    let snapshot = app_state::data(cx).snapshot.clone();
                    let Some(tx) = value.flatten().and_then(|id| snapshot.txs.get(id)) else {
                        return;
                    };
                    let (day, amount) = (tx.booking_date, tx.amount.abs());
                    let text = format::decimal(amount.to_decimal(), 2, crate::ui::locale(cx));
                    this.date
                        .update(cx, |state, cx| state.set_date(day, window, cx));
                    this.amount
                        .update(cx, |input, cx| input.set_value(text, window, cx));
                    cx.notify();
                },
            ));
            PaymentForm {
                loan,
                editing,
                date,
                amount,
                note: note_input,
                tx,
                error: None,
                _subscriptions: subscriptions,
            }
        });
        open_sheet(title, form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let Some(date) = picked_date(&self.date, cx) else {
            self.error = Some(tr("admin.error.date_required"));
            cx.notify();
            return;
        };
        let amount = match Money::parse_user_input(&self.amount.read(cx).value()) {
            Ok(amount) => amount,
            Err(error) => {
                self.error = Some(tr(error.i18n_key()));
                cx.notify();
                return;
            }
        };
        let note_text = self.note.read(cx).value().trim().to_string();
        let payment = NewLoanPayment {
            loan_id: self.loan.id,
            date,
            amount,
            tx_id: forms::selected_value(&self.tx, cx).flatten(),
            note: (!note_text.is_empty()).then_some(note_text),
        };
        let editing = self.editing.clone();
        if let Some(key) =
            loans::validate_payment(&snapshot, &payment, editing.as_ref().map(|p| p.id))
        {
            self.error = Some(tr(key));
            cx.notify();
            return;
        }
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| {
                db.write(|conn| match editing {
                    Some(existing) => paraige_store::loan_payments::update(
                        conn,
                        &LoanPayment {
                            id: existing.id,
                            loan_id: payment.loan_id,
                            date: payment.date,
                            amount: payment.amount,
                            tx_id: payment.tx_id,
                            note: payment.note,
                            created_at: existing.created_at,
                        },
                    ),
                    None => paraige_store::loan_payments::insert(conn, &payment).map(|_| ()),
                })
            },
            |_, cx| feedback::notify_success(cx, tr("loans.payments.saved")),
        );
        window.close_sheet(cx);
    }
}

impl Render for PaymentForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut date_field = v_flex()
            .gap_1()
            .child(DatePicker::new(&self.date).placeholder(tr("transactions.pick_date")));
        if let Some(date) = picked_date(&self.date, cx) {
            let last = dates::add_months(loans::end_date(&self.loan), 1);
            if date < self.loan.start_date || date > last {
                date_field = date_field.child(note(cx, tr("loans.payments.date_outside"), true));
            }
        }
        let mut body = v_flex()
            .gap_4()
            .child(forms::form_row(
                cx,
                tr("loans.payments.tx"),
                v_flex().gap_1().child(Select::new(&self.tx)).child(note(
                    cx,
                    tr("loans.payments.tx_help"),
                    false,
                )),
                None,
            ))
            .child(forms::form_row(cx, tr("admin.date"), date_field, None))
            .child(forms::form_row(
                cx,
                tr("admin.amount"),
                Input::new(&self.amount),
                None,
            ))
            .child(forms::form_row(
                cx,
                tr("loans.payments.note"),
                Input::new(&self.note),
                None,
            ));
        if let Some(error) = &self.error {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        body.child(save_cancel(
            Button::new("save")
                .label(tr("common.save"))
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Payments from the transactions
// ---------------------------------------------------------------------------------------------

/// The debits of the linked account that look like installments, all ticked; "Enregistrer N
/// paiements" records them in one write.
pub struct CandidatesForm {
    loan: Loan,
    candidates: Vec<TxId>,
    checked: BTreeSet<TxId>,
}

impl CandidatesForm {
    pub fn open(loan: Loan, window: &mut Window, cx: &mut App) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let candidates = loans::payment_candidates(&snapshot, &loan, dates::today());
        let checked = candidates.iter().copied().collect();
        let form = cx.new(|_| CandidatesForm {
            loan,
            candidates,
            checked,
        });
        open_sheet(tr("loans.payments.from_txs"), form, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let payments: Vec<NewLoanPayment> = self
            .candidates
            .iter()
            .filter(|id| self.checked.contains(id))
            .filter_map(|id| snapshot.txs.get(*id))
            .map(|tx| NewLoanPayment {
                loan_id: self.loan.id,
                date: tx.booking_date,
                amount: tx.amount.abs(),
                tx_id: Some(tx.id),
                note: None,
            })
            .collect();
        if payments.is_empty() {
            return;
        }
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| db.write(|conn| paraige_store::loan_payments::insert_many(conn, &payments)),
            |count, cx| {
                let message = rust_i18n::t!("loans.payments.recorded", count = count).into_owned();
                feedback::notify_success(cx, message);
            },
        );
        window.close_sheet(cx);
    }
}

impl Render for CandidatesForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loan.linked_account_id.is_none() {
            let loan_id = self.loan.id;
            return v_flex()
                .gap_3()
                .child(note(cx, tr("loans.payments.no_linked_account"), false))
                .child(
                    h_flex().child(
                        Button::new("edit-loan")
                            .label(tr("admin.edit"))
                            .small()
                            .on_click(move |_, window, cx| {
                                window.close_sheet(cx);
                                LoanForm::open(Some(loan_id), window, cx);
                            }),
                    ),
                );
        }
        if self.candidates.is_empty() {
            return v_flex().child(note(cx, tr("loans.payments.no_candidates"), false));
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let mut list = v_flex().gap_1();
        for id in &self.candidates {
            let Some(tx) = snapshot.txs.get(*id) else {
                continue;
            };
            let id = *id;
            list = list.child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(
                        Checkbox::new(ElementId::NamedInteger("candidate".into(), id as u64))
                            .checked(self.checked.contains(&id))
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if *checked {
                                    this.checked.insert(id);
                                } else {
                                    this.checked.remove(&id);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(80.))
                            .child(format::date(tx.booking_date, locale)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(tx.description.clone()),
                    )
                    .child(div().child(format::money(tx.amount, locale))),
            );
        }
        let count = self.checked.len();
        v_flex()
            .gap_4()
            .child(note(cx, tr("loans.payments.from_txs_help"), false))
            .child(list)
            .child(save_cancel(
                Button::new("save")
                    .label(rust_i18n::t!("loans.payments.record_n", count = count).into_owned())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ))
    }
}

/// "Enregistrer les échéances manquantes": confirmation listing the months, then one write.
pub fn record_missing_installments(loan: &Loan, window: &mut Window, cx: &mut App) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let note_text = tr("loans.payments.theoretical").to_string();
    let payments = loans::missing_installments(&snapshot, loan, dates::today(), &note_text);
    if payments.is_empty() {
        return;
    }
    let months = payments
        .iter()
        .map(|payment| format::month_label(paraige_core::YearMonth::of(payment.date), locale(cx)))
        .collect::<Vec<_>>()
        .join(", ");
    let message = rust_i18n::t!(
        "loans.payments.missing_message",
        count = payments.len(),
        months = months
    )
    .into_owned();
    feedback::confirm_dialog(
        window,
        cx,
        tr("loans.payments.missing_title"),
        message,
        tr("loans.payments.record"),
        false,
        move |_, cx| {
            let payments = payments.clone();
            app_state::run_write_then(
                cx,
                tr("admin.save_failed"),
                move |db| {
                    db.write(|conn| paraige_store::loan_payments::insert_many(conn, &payments))
                },
                |count, cx| {
                    let message =
                        rust_i18n::t!("loans.payments.recorded", count = count).into_owned();
                    feedback::notify_success(cx, message);
                },
            );
        },
    );
}

/// The payments' difference with the schedule: green ahead, grey up to date, red behind;
/// always with the words.
pub fn difference_text(cx: &App, difference: Money) -> gpui_kit::Div {
    let (key, color) = if difference.is_positive() {
        ("loans.payments.ahead", cx.theme().success)
    } else if difference.is_negative() {
        ("loans.payments.behind", cx.theme().danger)
    } else {
        ("loans.payments.up_to_date", cx.theme().muted_foreground)
    };
    h_flex()
        .gap_1()
        .text_color(color)
        .child(format::money_signed(difference, locale(cx)))
        .child(format!("({})", tr(key)))
}

/// Owners of a loan, for the lists ("Alex 50 % · Eva 50 %").
pub fn borrowers(loan: &Loan, cx: &App) -> String {
    forms::owners_label(&app_state::data(cx).snapshot, &loan.owners, locale(cx))
}
