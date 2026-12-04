//! Administration › Emprunts: the loans and their recorded payments (RUST/16).

use std::collections::BTreeSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window, div, px,
};
use paraige_core::analytics::loans;
use paraige_core::ids::{LoanId, LoanPaymentId};
use paraige_core::model::{Loan, LoanPayment};
use paraige_core::{Decimal, dates, decimal, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::loan_forms::{
    CandidatesForm, LoanForm, PaymentForm, borrowers, difference_text, record_missing_installments,
};
use crate::ui::mini_table::{flex_col, mini_table, num_col, text_col};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::{feedback, layout, locale, values};

/// Height of one table row, to size the tables to their content.
const ROW_HEIGHT: f32 = 33.;

fn muted_text(cx: &App, text: impl Into<SharedString>) -> AnyElement {
    div()
        .w_full()
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

pub struct AdminLoansPage {
    _data: Subscription,
}

impl AdminLoansPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminLoansPage {
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for AdminLoansPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let overview = loans::loans_overview(&snapshot, None, dates::today());
        let ordered: Vec<&Loan> = overview
            .active
            .iter()
            .chain(&overview.ended)
            .filter_map(|id| snapshot.loans.iter().find(|loan| loan.id == *id))
            .collect();
        let rows: Vec<Vec<AnyElement>> = ordered
            .iter()
            .map(|loan| {
                let id = loan.id;
                let payments = snapshot.payments_of(id);
                let last = payments.iter().map(|payment| payment.date).max();
                let payments_text = match last {
                    Some(date) => rust_i18n::t!(
                        "loans.payments.count_last",
                        count = payments.len(),
                        date = format::date(date, locale)
                    )
                    .into_owned(),
                    None => tr("loans.payments.none").to_string(),
                };
                let lender = loan
                    .lender_bank_id
                    .and_then(|id| snapshot.bank(id))
                    .map(|bank| bank.name.clone())
                    .unwrap_or_default();
                let account = loan
                    .linked_account_id
                    .map(|id| snapshot.account_label(id))
                    .unwrap_or_default();
                vec![
                    Button::new(ElementId::NamedInteger("loan-open".into(), id as u64))
                        .label(loan.name.clone())
                        .link()
                        .small()
                        .on_click(move |_, _, cx| {
                            app_state::navigate_to(Route::AdminLoanDetail { id }, cx)
                        })
                        .into_any_element(),
                    muted_text(cx, borrowers(loan, cx)),
                    muted_text(cx, lender),
                    muted_text(cx, account),
                    values::money_in(cx, loan.principal, &loan.currency).into_any_element(),
                    div()
                        .child(format::percent(
                            decimal::to_f64(loan.annual_rate * Decimal::ONE_HUNDRED),
                            2,
                            locale,
                        ))
                        .into_any_element(),
                    div()
                        .child(rust_i18n::t!("loans.months", count = loan.term_months).into_owned())
                        .into_any_element(),
                    div()
                        .child(format::date(loan.start_date, locale))
                        .into_any_element(),
                    muted_text(cx, payments_text),
                ]
            })
            .collect();
        let new_loan = Button::new("new-loan")
            .label(tr("loans.new"))
            .icon(IconName::Plus)
            .primary()
            .small()
            .on_click(|_, window, cx| LoanForm::open(None, window, cx));
        let content = if rows.is_empty() {
            feedback::empty_state(
                cx,
                IconName::ScrollText,
                tr("loans.empty"),
                tr("loans.empty_text"),
                None,
            )
        } else {
            layout::card(
                cx,
                None,
                mini_table(
                    cx,
                    &[
                        flex_col(tr("loans.name")),
                        text_col(tr("loans.borrowers"), 150.),
                        text_col(tr("loans.lender"), 120.),
                        text_col(tr("loans.linked_account"), 150.),
                        num_col(tr("loans.principal"), 110.),
                        num_col(tr("loans.rate_short"), 70.),
                        num_col(tr("loans.term_short"), 80.),
                        num_col(tr("loans.start"), 90.),
                        text_col(tr("loans.payments.title"), 170.),
                    ],
                    rows,
                    None,
                ),
            )
        };
        layout::page(cx, tr("nav.admin_loans"), new_loan, content)
    }
}

/// A loan: its characteristics and its payments (add, from the transactions, missing
/// installments, edit, delete).
pub struct AdminLoanDetailPage {
    id: LoanId,
    key: ViewKey,
    payments: Entity<TableState<SimpleTable>>,
    /// Payment of each table row (most recent first).
    payment_ids: Vec<LoanPaymentId>,
    selection: BTreeSet<usize>,
    _data: Subscription,
}

impl AdminLoanDetailPage {
    pub fn new(id: LoanId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let payments = payments_table(cx.entity().downgrade(), window, cx);
        let mut page = AdminLoanDetailPage {
            id,
            key: app_state::view_key(cx),
            payments,
            payment_ids: Vec::new(),
            selection: BTreeSet::new(),
            _data: cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    this.payments = payments_table(cx.entity().downgrade(), window, cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
        };
        page.refresh(cx);
        page
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let currency: SharedString = snapshot
            .loans
            .iter()
            .find(|loan| loan.id == self.id)
            .map_or_else(|| "EUR".into(), |loan| loan.currency.clone().into());
        let mut payments: Vec<LoanPayment> = snapshot.payments_of(self.id).to_vec();
        payments.sort_by_key(|payment| std::cmp::Reverse((payment.date, payment.id)));
        self.payment_ids = payments.iter().map(|payment| payment.id).collect();
        let rows: Vec<Vec<Cell>> = payments
            .iter()
            .map(|payment| {
                let tx = payment.tx_id.and_then(|id| snapshot.txs.get(id)).map(|tx| {
                    format!(
                        "{} {} — {}",
                        format::date(tx.booking_date, locale),
                        tx.description,
                        snapshot.account_label(tx.account_id)
                    )
                });
                vec![
                    Cell::Date(payment.date),
                    Cell::MoneyIn {
                        amount: payment.amount,
                        currency: currency.clone(),
                    },
                    Cell::Muted(tx.unwrap_or_else(|| "—".into()).into()),
                    Cell::Muted(payment.note.clone().unwrap_or_default().into()),
                ]
            })
            .collect();
        self.selection.clear();
        self.payments.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows, None);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn selected_payments(&self, cx: &App) -> Vec<LoanPayment> {
        let snapshot = &app_state::data(cx).snapshot;
        self.selection
            .iter()
            .filter_map(|&index| self.payment_ids.get(index))
            .filter_map(|id| {
                snapshot
                    .loan_payments
                    .iter()
                    .find(|payment| payment.id == *id)
            })
            .cloned()
            .collect()
    }

    fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<LoanPaymentId> = self
            .selected_payments(cx)
            .iter()
            .map(|payment| payment.id)
            .collect();
        let message =
            rust_i18n::t!("loans.payments.delete_message", count = ids.len()).into_owned();
        feedback::confirm_dialog(
            window,
            cx,
            tr("loans.payments.delete_title"),
            message,
            tr("admin.delete"),
            true,
            move |_, cx| {
                let ids = ids.clone();
                app_state::run_write(cx, tr("admin.delete_failed"), move |db| {
                    db.write(|conn| {
                        for id in &ids {
                            paraige_store::loan_payments::delete(conn, *id)?;
                        }
                        Ok(())
                    })
                });
            },
        );
    }

    fn render_loan(&self, loan: &Loan, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let detail = loans::loan_detail(&snapshot, loan, dates::today());
        let cell = |label: &str, value: String| {
            v_flex()
                .gap_0p5()
                .min_w(px(150.))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(label).to_uppercase()),
                )
                .child(div().child(value))
        };
        let lender = loan
            .lender_bank_id
            .and_then(|id| snapshot.bank(id))
            .map_or_else(|| "—".to_string(), |bank| bank.name.clone());
        let account = loan
            .linked_account_id
            .map_or_else(|| "—".to_string(), |id| snapshot.account_label(id));
        layout::card(
            cx,
            Some(tr("loans.characteristics")),
            h_flex()
                .flex_wrap()
                .gap_x_8()
                .gap_y_4()
                .text_sm()
                .child(cell("loans.borrowers", borrowers(loan, cx)))
                .child(cell("loans.lender", lender))
                .child(cell("loans.linked_account", account))
                .child(cell(
                    "loans.principal",
                    format::money_in(loan.principal, &loan.currency, locale),
                ))
                .child(cell(
                    "loans.rate",
                    format::percent(
                        decimal::to_f64(loan.annual_rate * Decimal::ONE_HUNDRED),
                        3,
                        locale,
                    ),
                ))
                .child(cell(
                    "loans.term",
                    rust_i18n::t!("loans.months", count = loan.term_months).into_owned(),
                ))
                .child(cell("loans.start", format::date(loan.start_date, locale)))
                .child(cell("loans.end", format::date(detail.end_date, locale)))
                .child(cell(
                    "loans.monthly_payment",
                    format::money_in(detail.monthly_payment, &loan.currency, locale),
                )),
        )
    }

    fn render_payments(&self, loan: &Loan, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let summary = loans::payments_summary(&snapshot, loan, dates::today());
        let title =
            rust_i18n::t!("loans.payments.recorded_title", count = summary.count).into_owned();
        let (loan_for_add, loan_for_txs, loan_for_missing) =
            (loan.clone(), loan.clone(), loan.clone());
        let buttons = h_flex()
            .gap_2()
            .child(
                Button::new("add-payment")
                    .label(tr("loans.payments.new"))
                    .icon(IconName::Plus)
                    .small()
                    .on_click(move |_, window, cx| {
                        PaymentForm::open(loan_for_add.clone(), None, window, cx)
                    }),
            )
            .child(
                Button::new("from-txs")
                    .label(tr("loans.payments.from_txs"))
                    .small()
                    .on_click(move |_, window, cx| {
                        CandidatesForm::open(loan_for_txs.clone(), window, cx)
                    }),
            );
        let totals = h_flex()
            .flex_wrap()
            .gap_x_6()
            .gap_y_1()
            .text_sm()
            .child(format!(
                "{} {}",
                tr("loans.payments.total_recorded"),
                format::money_in(summary.total_recorded, &loan.currency, locale)
            ))
            .child(format!(
                "{} {}",
                tr("loans.payments.expected"),
                format::money_in(summary.expected_to_date, &loan.currency, locale)
            ))
            .child(
                h_flex()
                    .gap_1()
                    .child(tr("loans.payments.difference"))
                    .child(difference_text(cx, summary.difference, &loan.currency)),
            );
        let mut body = v_flex().gap_3().child(
            h_flex()
                .justify_between()
                .child(layout::section_title(cx, title))
                .child(buttons),
        );
        body = body.child(totals);
        if !summary.missing_months.is_empty() {
            let shown: Vec<String> = summary
                .missing_months
                .iter()
                .rev()
                .take(6)
                .map(|month| format::month_label(*month, locale))
                .collect();
            let text = rust_i18n::t!(
                "loans.payments.missing",
                count = summary.missing_months.len(),
                months = shown.join(", ")
            )
            .into_owned();
            body = body.child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().text_color(cx.theme().warning).child(text))
                    .child(
                        Button::new("record-missing")
                            .label(tr("loans.payments.record_missing"))
                            .ghost()
                            .small()
                            .on_click(move |_, window, cx| {
                                record_missing_installments(&loan_for_missing, window, cx)
                            }),
                    ),
            );
        }
        // Recorded payments that a debit of the linked account matches: linked in one go.
        let suggestions = loans::link_suggestions(&snapshot, loan);
        if !suggestions.is_empty() {
            let count = suggestions.len();
            let text = rust_i18n::t!("loans.payments.link_found", count = count).into_owned();
            body = body.child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().text_color(cx.theme().info).child(text))
                    .child(
                        Button::new("link-payments")
                            .label(tr("loans.payments.link"))
                            .ghost()
                            .small()
                            .on_click(move |_, window, cx| {
                                link_payments(suggestions.clone(), window, cx)
                            }),
                    ),
            );
        }
        let selected = self.selected_payments(cx);
        let edit_target = (selected.len() == 1).then(|| selected[0].clone());
        let loan_for_edit = loan.clone();
        let actions = h_flex()
            .gap_2()
            .child(
                Button::new("edit-payment")
                    .label(tr("admin.edit"))
                    .small()
                    .disabled(edit_target.is_none())
                    .on_click(move |_, window, cx| {
                        if let Some(payment) = edit_target.clone() {
                            PaymentForm::open(loan_for_edit.clone(), Some(payment), window, cx);
                        }
                    }),
            )
            .child(
                Button::new("delete-payments")
                    .label(
                        rust_i18n::t!("admin.delete_selection", count = selected.len())
                            .into_owned(),
                    )
                    .icon(IconName::X)
                    .danger()
                    .small()
                    .disabled(selected.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.delete_selection(window, cx))),
            );
        let rows = self.payment_ids.len();
        let height = ((rows.min(12) + 1) as f32 * ROW_HEIGHT + 8.).max(140.);
        layout::card(
            cx,
            None,
            body.child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("loans.payments.select_help")),
                    )
                    .child(actions),
            )
            .child(div().h(px(height)).child(DataTable::new(&self.payments))),
        )
    }
}

impl Render for AdminLoanDetailPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let back = Button::new("back-loans")
            .label(tr("nav.admin_loans"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminLoans, cx));
        let Some(loan) = snapshot
            .loans
            .iter()
            .find(|loan| loan.id == self.id)
            .cloned()
        else {
            return layout::page(
                cx,
                tr("nav.admin_loan_detail"),
                back,
                feedback::empty_state(cx, IconName::ScrollText, tr("admin.not_found"), "", None),
            );
        };
        let id = self.id;
        let payment_count = snapshot.payments_of(id).len();
        let actions = h_flex()
            .gap_2()
            .child(back)
            .child(
                Button::new("loan-tracking")
                    .label(tr("loans.see_tracking"))
                    .small()
                    .on_click(move |_, _, cx| app_state::navigate_to(Route::LoanDetail { id }, cx)),
            )
            .child(
                Button::new("edit-loan")
                    .label(tr("admin.edit"))
                    .small()
                    .on_click(move |_, window, cx| LoanForm::open(Some(id), window, cx)),
            )
            .child(
                Button::new("delete-loan")
                    .label(tr("admin.delete"))
                    .danger()
                    .small()
                    .on_click(move |_, window, cx| {
                        let message = rust_i18n::t!("loans.delete_message", count = payment_count)
                            .into_owned();
                        feedback::confirm_dialog(
                            window,
                            cx,
                            tr("loans.delete_title"),
                            message,
                            tr("admin.delete"),
                            true,
                            move |_, cx| {
                                app_state::run_write_then(
                                    cx,
                                    tr("admin.delete_failed"),
                                    move |db| {
                                        db.write(|conn| paraige_store::loans::delete(conn, id))
                                    },
                                    |_, cx| app_state::navigate_to(Route::AdminLoans, cx),
                                );
                            },
                        );
                    }),
            );
        let details = self.render_loan(&loan, cx);
        let payments = self.render_payments(&loan, cx);
        layout::page(
            cx,
            loan.name.clone(),
            actions,
            v_flex().gap_4().child(details).child(payments),
        )
    }
}

/// Payments: Date | Montant | Mouvement lié | Note, multiple selection.
fn payments_table(
    page: WeakEntity<AdminLoanDetailPage>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TableState<SimpleTable>> {
    SimpleTable::new(
        vec![
            ColumnDef::text("date", tr("admin.date"), 110.),
            ColumnDef::number("amount", tr("admin.amount"), 130.),
            ColumnDef::text("tx", tr("loans.payments.tx"), 420.),
            ColumnDef::text("note", tr("loans.payments.note"), 220.),
        ],
        Vec::new(),
    )
    .empty_message(tr("loans.payments.none"))
    .selectable(move |selection, _, cx| {
        let selection = selection.clone();
        let _ = page.update(cx, |this, cx| {
            this.selection = selection;
            cx.notify();
        });
    })
    .into_state(window, cx)
}

/// Links recorded payments to their debits after confirmation (Récap: their principal is then
/// savings, not spending).
fn link_payments(
    pairs: Vec<(paraige_core::ids::LoanPaymentId, paraige_core::ids::TxId)>,
    window: &mut Window,
    cx: &mut App,
) {
    let count = pairs.len();
    feedback::confirm_dialog(
        window,
        cx,
        tr("loans.payments.link_title"),
        rust_i18n::t!(
            "loans.payments.link_message",
            count = count,
            days = loans::LINK_MAX_DAYS
        )
        .into_owned(),
        tr("loans.payments.link"),
        false,
        move |_, cx| {
            let pairs = pairs.clone();
            app_state::run_write_then(
                cx,
                tr("admin.save_failed"),
                move |db| {
                    db.write(|conn| {
                        let payments = paraige_store::loan_payments::list_all(conn)?;
                        for (payment_id, tx_id) in &pairs {
                            if let Some(payment) = payments.iter().find(|p| p.id == *payment_id) {
                                let mut linked = payment.clone();
                                linked.tx_id = Some(*tx_id);
                                paraige_store::loan_payments::update(conn, &linked)?;
                            }
                        }
                        Ok(pairs.len())
                    })
                },
                |count, cx| {
                    feedback::notify_success(
                        cx,
                        rust_i18n::t!("loans.payments.linked", count = count).into_owned(),
                    )
                },
            );
        },
    );
}
