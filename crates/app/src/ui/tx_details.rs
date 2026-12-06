//! Side panel with every detail of a transaction and its category (RUST/10), opened from
//! the transactions list, the fixed charges calendar…

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::select::Select;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _, Window, div, px};
use paraige_core::format;
use paraige_core::ids::TxId;
use paraige_core::model::LinkMode;

use crate::app_state;
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::forms::{self, ChoiceSelect};
use crate::ui::{locale, tx_actions, values};

/// "Mouvements similaires": receives the label (only offered when given).
pub type OnSimilar = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Opens the panel of `tx_id`: details, category (saved by "Enregistrer"), "Créer une règle…".
pub fn open(tx_id: TxId, similar: Option<OnSimilar>, window: &mut Window, cx: &mut App) {
    let snapshot = app_state::data(cx).snapshot.clone();
    let Some(tx) = snapshot.txs.get(tx_id).cloned() else {
        return;
    };
    let category = forms::choice_select(
        forms::category_choices(&snapshot),
        Some(tx.category_id),
        window,
        cx,
    );
    window.open_sheet(cx, move |sheet, _, cx| {
        let description = tx.description.clone();
        let rule_description = tx.description.clone();
        let category_for_save = category.clone();
        let mut footer = h_flex().w_full().gap_2();
        if let Some(similar) = similar.clone() {
            footer = footer.child(
                Button::new("similar")
                    .label(tr("transactions.similar"))
                    .icon(IconName::Search)
                    .small()
                    .on_click(move |_, window, cx| {
                        window.close_sheet(cx);
                        similar(description.clone(), window, cx);
                    }),
            );
        }
        sheet
            .size(px(460.))
            .title(tr("transactions.details"))
            .child(details_body(&snapshot, &tx, &category, cx))
            .footer(
                footer
                    .child(
                        Button::new("create-rule")
                            .label(tr("transactions.create_rule"))
                            .small()
                            .on_click(move |_, window, cx| {
                                window.close_sheet(cx);
                                let prefill =
                                    paraige_core::categorize::normalize(&rule_description);
                                app_state::navigate_to(
                                    Route::Categorization {
                                        prefill: Some(prefill),
                                    },
                                    cx,
                                );
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("save-category")
                            .label(tr("common.save"))
                            .primary()
                            .small()
                            .on_click(move |_, window, cx| {
                                if let Some(category) =
                                    forms::selected_value(&category_for_save, cx)
                                {
                                    tx_actions::apply_category(vec![tx_id], category, cx);
                                }
                                window.close_sheet(cx);
                            }),
                    ),
            )
    });
}

/// Fields of the details panel: dates, labels, account, owners, amount, category, import,
/// holidays, loan payment, fingerprint.
fn details_body(
    s: &paraige_core::snapshot::Snapshot,
    tx: &paraige_core::model::Tx,
    category: &ChoiceSelect,
    cx: &App,
) -> Div {
    let locale = locale(cx);
    let row = |label: SharedString, value: String| {
        v_flex()
            .gap_0p5()
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().foreground)
                    .child(value),
            )
    };
    let owners = s
        .account(tx.account_id)
        .map(|account| account.owners.clone())
        .unwrap_or_default();
    let mut body = v_flex().gap_3().child(
        div().text_2xl().child(
            values::number_colored(
                cx,
                format::money_signed_in(tx.amount, &tx.currency, locale),
                tx.amount,
            )
            .text_left(),
        ),
    );
    // Another currency: what it is worth, and at which rate (that of the booking day).
    let reference = s.reference_currency();
    if tx.currency != reference {
        let converted = match (
            s.tx_amount(tx),
            s.fx_rate(&tx.currency, reference, tx.booking_date),
        ) {
            (Some(amount), Some(rate)) => rust_i18n::t!(
                "transactions.converted",
                amount = format::money_signed(amount, locale),
                rate = format!("1 {} = {}", tx.currency, format::price(rate, 4, locale)),
                date = format::date(tx.booking_date, locale)
            )
            .into_owned(),
            _ => tr("transactions.no_rate").to_string(),
        };
        body = body.child(row(tr("transactions.converted_label"), converted));
    }
    body = body
        .child(row(
            tr("transactions.date"),
            format::date(tx.booking_date, locale),
        ))
        .child(row(
            tr("transactions.value_date"),
            tx.value_date
                .map_or("—".to_string(), |date| format::date(date, locale)),
        ))
        .child(row(tr("transactions.description"), tx.description.clone()))
        .child(row(
            tr("transactions.raw_description"),
            tx.raw_description.clone().unwrap_or_else(|| "—".into()),
        ))
        .child(row(tr("accounts.account"), s.account_label(tx.account_id)))
        .child(row(
            tr("accounts.owners"),
            forms::owners_label(s, &owners, locale),
        ))
        .child(row(tr("transactions.currency"), tx.currency.clone()))
        .child(forms::form_row(
            cx,
            tr("transactions.category"),
            Select::new(category).small(),
            None,
        ));

    let batch = tx
        .import_batch_id
        .and_then(|id| s.import_batches.iter().find(|batch| batch.id == id))
        .map(|batch| {
            format!(
                "{} · {}",
                batch
                    .file_name
                    .clone()
                    .unwrap_or_else(|| batch.source.clone()),
                batch.imported_at.strftime(format::date_pattern(locale))
            )
        });
    body = body.child(row(
        tr("transactions.import_batch"),
        batch.unwrap_or_else(|| "—".into()),
    ));

    let holidays: Vec<String> = s
        .holiday_links
        .iter()
        .filter(|link| link.tx_id == tx.id)
        .filter_map(|link| {
            let holiday = s
                .holidays
                .iter()
                .find(|holiday| holiday.id == link.holiday_id)?;
            let mode = match link.mode {
                LinkMode::Include => tr("link_mode.INCLUDE"),
                LinkMode::Exclude => tr("link_mode.EXCLUDE"),
            };
            Some(format!("{} ({mode})", holiday.title))
        })
        .collect();
    if !holidays.is_empty() {
        body = body.child(row(tr("nav.holidays"), holidays.join(", ")));
    }
    if let Some(payment) = s
        .loan_payments
        .iter()
        .find(|payment| payment.tx_id == Some(tx.id))
    {
        let loan = s
            .loans
            .iter()
            .find(|loan| loan.id == payment.loan_id)
            .map(|loan| loan.name.clone());
        body = body.child(row(tr("nav.loans"), loan.unwrap_or_default()));
    }
    body.child(
        div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(format!(
                "{} {}",
                tr("transactions.fingerprint"),
                tx.fingerprint
            )),
    )
}
