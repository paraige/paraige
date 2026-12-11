//! Pages › Emprunts: tracking of the loans (remaining principal, installments, progress) and
//! the page of one loan (schedule, chart, payments). Input is in Administration (RUST/16).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px, relative,
};
use paraige_core::analytics::loans::{self, LoanDetail};
use paraige_core::ids::LoanId;
use paraige_core::model::Loan;
use paraige_core::ownership::Holder;
use paraige_core::{Date, Money, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::loan_forms::{borrowers, difference_text};
use crate::ui::mini_table::{flex_col, mini_table_clickable, num_col, text_col};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::values::BadgeKind;
use crate::ui::{charts, feedback, filters, kpi, layout, locale, palette, values};

/// Progress bar "34/240 mois".
fn progress_bar(cx: &App, paid: u32, total: u32, width: f32) -> Div {
    let ratio = if total == 0 {
        0.
    } else {
        paid as f32 / total as f32
    };
    h_flex()
        .gap_2()
        .child(
            div()
                .w(px(width))
                .h_2()
                .rounded_full()
                .bg(cx.theme().muted)
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(ratio.min(1.)))
                        .bg(cx.theme().primary),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    rust_i18n::t!("loans.progress_months", paid = paid, total = total).into_owned(),
                ),
        )
}

pub struct LoansPage {
    owner: Option<Holder>,
    /// The owner filter was changed on the page: it no longer follows the default choice.
    owner_chosen: bool,
    _data: Subscription,
}

impl LoansPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        LoansPage {
            owner: crate::ui::filters::default_holder(cx),
            owner_chosen: false,
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for LoansPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Until changed on the page, the filter follows the default choice (the page may have
        // opened before the data was loaded).
        if !self.owner_chosen {
            self.owner = crate::ui::filters::default_holder(cx);
        }
        let snapshot = app_state::data(cx).snapshot.clone();
        let today = dates::today();
        let locale = locale(cx);
        let overview = loans::loans_overview(&snapshot, self.owner, today);
        let owner = self.owner;
        let actions = h_flex()
            .gap_4()
            .child(filters::owner_filter(
                cx,
                self.owner,
                cx.listener(|this, owner: &Option<Holder>, _, cx| {
                    this.owner = *owner;
                    this.owner_chosen = true;
                    cx.notify();
                }),
            ))
            .child(
                Button::new("manage-loans")
                    .label(tr("loans.manage"))
                    .ghost()
                    .small()
                    .on_click(|_, _, cx| app_state::navigate_to(Route::AdminLoans, cx)),
            );
        if overview.active.is_empty() && overview.ended.is_empty() {
            return layout::page(
                cx,
                tr("nav.loans"),
                actions,
                feedback::empty_state(
                    cx,
                    IconName::HandCoins,
                    tr("loans.empty"),
                    tr("loans.empty_text"),
                    None,
                ),
            );
        }
        let last_end = overview
            .last_end_date
            .map_or_else(|| "—".to_string(), |date| format::date(date, locale));
        let kpis = kpi::kpi_row([
            kpi::hero_tile(
                cx,
                tr("loans.total_remaining"),
                overview.total_remaining,
                None,
            ),
            kpi::kpi_tile(cx, tr("loans.total_monthly"), overview.total_monthly, None),
            v_flex()
                .gap_1()
                .p_4()
                .min_w_48()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("loans.last_end").to_uppercase()),
                )
                .child(div().text_2xl().child(last_end)),
        ]);
        let ordered: Vec<(&Loan, bool)> = overview
            .active
            .iter()
            .map(|id| (id, false))
            .chain(overview.ended.iter().map(|id| (id, true)))
            .filter_map(|(id, ended)| {
                snapshot
                    .loans
                    .iter()
                    .find(|loan| loan.id == *id)
                    .map(|loan| (loan, ended))
            })
            .collect();
        let ids: Vec<LoanId> = ordered.iter().map(|(loan, _)| loan.id).collect();
        let rows: Vec<Vec<AnyElement>> = ordered
            .iter()
            .map(|(loan, ended)| {
                let detail = loans::loan_detail(&snapshot, loan, today);
                let share = snapshot
                    .share_for(&loan.owners, owner)
                    .unwrap_or(paraige_core::ownership::Share::FULL);
                let muted = cx.theme().muted_foreground;
                let text = |value: String| {
                    let cell = div().w_full().truncate().child(value);
                    if *ended { cell.text_color(muted) } else { cell }.into_any_element()
                };
                let lender = loan
                    .lender_bank_id
                    .and_then(|id| snapshot.bank(id))
                    .map(|bank| bank.name.clone())
                    .unwrap_or_default();
                let last_payment = detail
                    .payments
                    .last_payment_date
                    .map_or_else(|| "—".to_string(), |date| format::date(date, locale));
                vec![
                    text(loan.name.clone()),
                    text(borrowers(loan, cx)),
                    text(lender),
                    values::money_in(cx, share.apply(detail.monthly_payment), &loan.currency)
                        .into_any_element(),
                    values::money_in(cx, share.apply(detail.remaining), &loan.currency)
                        .into_any_element(),
                    progress_bar(cx, detail.paid_months, loan.term_months, 90.).into_any_element(),
                    text(format::date(detail.end_date, locale)),
                    text(last_payment),
                ]
            })
            .collect();
        let table = mini_table_clickable(
            cx,
            "loan-row",
            &[
                flex_col(tr("loans.name")),
                text_col(tr("loans.borrowers"), 150.),
                text_col(tr("loans.lender"), 120.),
                num_col(tr("loans.monthly_payment"), 110.),
                num_col(tr("loans.remaining"), 120.),
                text_col(tr("loans.progress"), 190.),
                text_col(tr("loans.end"), 90.),
                text_col(tr("loans.last_payment"), 110.),
            ],
            rows,
            move |index, _, cx| app_state::navigate_to(Route::LoanDetail { id: ids[index] }, cx),
        );
        layout::page(
            cx,
            tr("nav.loans"),
            actions,
            v_flex()
                .gap_4()
                .child(kpis)
                .child(layout::card(cx, None, table)),
        )
    }
}

/// One loan: details, progress, chart of the remaining principal, payments, schedule.
pub struct LoanDetailPage {
    id: LoanId,
    key: ViewKey,
    schedule: Entity<TableState<SimpleTable>>,
    _data: Subscription,
}

impl LoanDetailPage {
    pub fn new(id: LoanId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let schedule = schedule_table(window, cx);
        let mut page = LoanDetailPage {
            id,
            key: app_state::view_key(cx),
            schedule,
            _data: cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    this.schedule = schedule_table(window, cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
        };
        page.refresh(cx);
        page
    }

    /// Fills the schedule and scrolls to the current installment.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let Some(loan) = snapshot.loans.iter().find(|loan| loan.id == self.id) else {
            return;
        };
        let detail = loans::loan_detail(&snapshot, loan, dates::today());
        let currency: SharedString = loan.currency.clone().into();
        let paid_label = tr("loans.paid");
        let current_label = tr("loans.current");
        let rows: Vec<Vec<Cell>> = detail
            .schedule
            .iter()
            .map(|row| {
                let number: Cell = if row.is_current {
                    Cell::TextBadge {
                        text: row.number.to_string().into(),
                        badge: current_label.clone(),
                        kind: BadgeKind::Info,
                    }
                } else if row.is_past {
                    Cell::Muted(row.number.to_string().into())
                } else {
                    Cell::Text(row.number.to_string().into())
                };
                let paid = if detail
                    .recorded_months
                    .contains(&paraige_core::YearMonth::of(row.date))
                {
                    Cell::Badge(paid_label.clone(), BadgeKind::Success)
                } else {
                    Cell::Empty
                };
                vec![
                    number,
                    Cell::Date(row.date),
                    Cell::MoneyIn {
                        amount: row.payment,
                        currency: currency.clone(),
                    },
                    Cell::MoneyIn {
                        amount: row.principal,
                        currency: currency.clone(),
                    },
                    Cell::MoneyIn {
                        amount: row.interest,
                        currency: currency.clone(),
                    },
                    Cell::MoneyIn {
                        amount: row.remaining,
                        currency: currency.clone(),
                    },
                    paid,
                ]
            })
            .collect();
        let current = detail
            .schedule
            .iter()
            .position(|row| row.is_current)
            .or_else(|| detail.schedule.iter().rposition(|row| row.is_past));
        self.schedule.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows, None);
            state.refresh(cx);
            if let Some(row) = current {
                state.scroll_to_row(row, cx);
            }
        });
        cx.notify();
    }

    fn render_details(&self, loan: &Loan, detail: &LoanDetail, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let cell = |label: &str, value: AnyElement| {
            v_flex()
                .gap_0p5()
                .min_w(px(140.))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(label).to_uppercase()),
                )
                .child(value)
        };
        let text = |value: String| div().child(value).into_any_element();
        let lender: AnyElement = match loan.lender_bank_id.and_then(|id| snapshot.bank(id)) {
            Some(bank) => {
                let id = bank.id;
                values::link("lender-link", bank.name.clone(), cx, move |_, _, cx| {
                    app_state::navigate_to(Route::AdminBankDetail { id }, cx)
                })
            }
            None => text("—".into()),
        };
        let account: AnyElement = match loan.linked_account_id {
            Some(id) => values::link(
                "account-link",
                snapshot.account_label(id),
                cx,
                move |_, _, cx| app_state::navigate_to(Route::AdminAccountDetail { id }, cx),
            ),
            None => text("—".into()),
        };
        layout::card(
            cx,
            Some(tr("loans.characteristics")),
            h_flex()
                .flex_wrap()
                .gap_x_8()
                .gap_y_4()
                .text_sm()
                .child(cell("loans.borrowers", text(borrowers(loan, cx))))
                .child(cell("loans.lender", lender))
                .child(cell("loans.linked_account", account))
                .child(cell(
                    "loans.principal",
                    text(format::money_in(loan.principal, &loan.currency, locale)),
                ))
                .child(cell(
                    "loans.rate",
                    text(format::percent(
                        paraige_core::decimal::to_f64(
                            loan.annual_rate * paraige_core::Decimal::ONE_HUNDRED,
                        ),
                        3,
                        locale,
                    )),
                ))
                .child(cell(
                    "loans.term",
                    text(
                        rust_i18n::t!(
                            "loans.term_years",
                            months = loan.term_months,
                            years = format::decimal(
                                paraige_core::Decimal::from(loan.term_months)
                                    / paraige_core::Decimal::from(12),
                                1,
                                locale
                            )
                        )
                        .into_owned(),
                    ),
                ))
                .child(cell(
                    "loans.monthly_payment",
                    text(format::money_in(
                        detail.monthly_payment,
                        &loan.currency,
                        locale,
                    )),
                ))
                .child(cell(
                    "loans.start",
                    text(format::date(loan.start_date, locale)),
                ))
                .child(cell(
                    "loans.end",
                    text(format::date(detail.end_date, locale)),
                )),
        )
    }

    fn render_progress(&self, loan: &Loan, detail: &LoanDetail, cx: &App) -> Div {
        let locale = locale(cx);
        let figure = |label: &str, value: Money| {
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(label).to_uppercase()),
                )
                .child(
                    div()
                        .text_lg()
                        .child(format::money_in(value, &loan.currency, locale)),
                )
        };
        layout::card(
            cx,
            Some(tr("loans.progress")),
            v_flex()
                .gap_4()
                .child(
                    h_flex()
                        .gap_3()
                        .child(progress_bar(cx, detail.paid_months, loan.term_months, 420.))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(format!("{} %", detail.progress_pct)),
                        ),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_x_10()
                        .gap_y_3()
                        .child(figure("loans.paid_to_date", detail.paid_to_date))
                        .child(figure("loans.remaining", detail.remaining))
                        .child(figure("loans.total_interest", detail.total_interest))
                        .child(figure("loans.total_cost", detail.total_cost)),
                ),
        )
    }

    /// Remaining principal after each installment.
    fn render_chart(&self, loan: &Loan, detail: &LoanDetail, cx: &App) -> Div {
        let dates_list: Vec<Date> = detail.schedule.iter().map(|row| row.date).collect();
        let values_list: Vec<f64> = detail
            .schedule
            .iter()
            .map(|row| row.remaining.to_f64())
            .collect();
        let body = if dates_list.len() < 2 {
            div()
                .py_8()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("common.no_data"))
        } else {
            charts::line(
                cx,
                "loan-remaining",
                &dates_list,
                &values_list,
                palette::series(0, cx),
            )
        };
        let today_text = rust_i18n::t!(
            "loans.remaining_today",
            amount = format::money_in(detail.remaining, &loan.currency, locale(cx))
        )
        .into_owned();
        layout::card(
            cx,
            Some(tr("loans.remaining_chart")),
            v_flex()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(today_text),
                )
                .child(body),
        )
    }

    fn render_payments(&self, loan: &Loan, detail: &LoanDetail, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let summary = &detail.payments;
        let id = loan.id;
        let currency = loan.currency.clone();
        let manage = Button::new("manage-payments")
            .label(tr("loans.payments.manage"))
            .ghost()
            .small()
            .on_click(move |_, _, cx| app_state::navigate_to(Route::AdminLoanDetail { id }, cx));
        let mut last: Vec<&paraige_core::model::LoanPayment> =
            snapshot.payments_of(id).iter().collect();
        last.sort_by_key(|payment| std::cmp::Reverse(payment.date));
        let mut list = v_flex().gap_1().text_sm();
        for payment in last.iter().take(5) {
            list = list.child(
                h_flex()
                    .justify_between()
                    .child(format::date(payment.date, locale))
                    .child(values::money_in(cx, payment.amount, &currency)),
            );
        }
        if last.is_empty() {
            list = list.child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("loans.payments.none")),
            );
        }
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("loans.payments.title")))
                        .child(manage),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .text_sm()
                        .child(format!(
                            "{} {}",
                            tr("loans.payments.total_recorded"),
                            format::money_in(summary.total_recorded, &currency, locale)
                        ))
                        .child(format!(
                            "{} {}",
                            tr("loans.payments.expected"),
                            format::money_in(summary.expected_to_date, &currency, locale)
                        ))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(tr("loans.payments.difference"))
                                .child(difference_text(cx, summary.difference, &currency)),
                        ),
                )
                .child(list),
        )
    }
}

impl Render for LoanDetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let back = Button::new("back-loans")
            .label(tr("nav.loans"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::Loans, cx));
        let Some(loan) = snapshot
            .loans
            .iter()
            .find(|loan| loan.id == self.id)
            .cloned()
        else {
            return layout::page(
                cx,
                tr("nav.loan_detail"),
                back,
                feedback::empty_state(cx, IconName::HandCoins, tr("admin.not_found"), "", None),
            );
        };
        let detail = loans::loan_detail(&snapshot, &loan, dates::today());
        let id = self.id;
        let actions = h_flex().gap_2().child(back).child(
            Button::new("manage-loan")
                .label(tr("loans.manage_one"))
                .small()
                .on_click(move |_, _, cx| {
                    app_state::navigate_to(Route::AdminLoanDetail { id }, cx)
                }),
        );
        let details = self.render_details(&loan, &detail, cx);
        let progress = self.render_progress(&loan, &detail, cx);
        let chart = self.render_chart(&loan, &detail, cx);
        let payments = self.render_payments(&loan, &detail, cx);
        let rows = detail.schedule.len();
        let height = ((rows.min(14) + 1) as f32 * 33. + 8.).max(160.);
        let schedule = layout::card(
            cx,
            Some(tr("loans.schedule")),
            div().h(px(height)).child(DataTable::new(&self.schedule)),
        );
        layout::page(
            cx,
            SharedString::from(loan.name.clone()),
            actions,
            v_flex()
                .gap_4()
                .child(details)
                .child(progress)
                .child(layout::grid2_weighted(window, chart, payments, 2., 1.))
                .child(schedule),
        )
    }
}

/// Schedule: n° | Date | Mensualité | Capital | Intérêts | Restant | Payé.
fn schedule_table(window: &mut Window, cx: &mut App) -> Entity<TableState<SimpleTable>> {
    SimpleTable::new(
        vec![
            ColumnDef::text("number", tr("loans.number"), 130.),
            ColumnDef::text("date", tr("admin.date"), 110.),
            ColumnDef::number("payment", tr("loans.monthly_payment"), 130.),
            ColumnDef::number("principal", tr("loans.principal_part"), 130.),
            ColumnDef::number("interest", tr("loans.interest_part"), 120.),
            ColumnDef::number("remaining", tr("loans.remaining"), 140.),
            ColumnDef::text("paid", tr("loans.paid"), 90.),
        ],
        Vec::new(),
    )
    .into_state(window, cx)
}
