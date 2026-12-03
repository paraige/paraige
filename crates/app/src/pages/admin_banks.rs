//! Administration › Banques: list and bank page with its accounts and CSV formats (RUST/13).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px,
};
use paraige_core::admin;
use paraige_core::ids::{AccountId, BankId};
use paraige_core::text::search_key;

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::BankForm;
use crate::ui::forms::owners_label;
use crate::ui::mini_table::{flex_col, mini_table_clickable, num_col, text_col};
use crate::ui::{feedback, layout, locale};

fn text(value: impl Into<SharedString>) -> AnyElement {
    div()
        .w_full()
        .truncate()
        .child(value.into())
        .into_any_element()
}

fn muted(cx: &App, value: impl Into<SharedString>) -> AnyElement {
    div()
        .w_full()
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(value.into())
        .into_any_element()
}

pub struct AdminBanksPage {
    _data: Subscription,
}

impl AdminBanksPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminBanksPage {
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for AdminBanksPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let new_bank = Button::new("new-bank")
            .label(tr("admin.bank_new"))
            .icon(IconName::Plus)
            .primary()
            .small()
            .on_click(|_, window, cx| BankForm::open(None, window, cx));

        let mut banks: Vec<&paraige_core::model::Bank> = snapshot.banks.iter().collect();
        banks.sort_by_key(|bank| search_key(&bank.name));
        let ids: Vec<BankId> = banks.iter().map(|bank| bank.id).collect();
        let rows: Vec<Vec<AnyElement>> = banks
            .iter()
            .map(|bank| {
                let usage = admin::bank_usage(&snapshot, bank.id);
                vec![
                    text(bank.name.clone()),
                    muted(cx, bank.country_code.clone().unwrap_or_default()),
                    text(usage.accounts.to_string()),
                    text(usage.csv_formats.to_string()),
                ]
            })
            .collect();
        let content = if rows.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Building2,
                tr("admin.banks_empty"),
                tr("admin.banks_empty_text"),
                None,
            )
        } else {
            layout::card(
                cx,
                None,
                mini_table_clickable(
                    cx,
                    "bank-row",
                    &[
                        flex_col(tr("admin.bank_name")),
                        text_col(tr("admin.country"), 70.),
                        num_col(tr("admin.col_accounts"), 90.),
                        num_col(tr("admin.col_csv_formats"), 110.),
                    ],
                    rows,
                    move |index, _, cx| {
                        app_state::navigate_to(Route::AdminBankDetail { id: ids[index] }, cx)
                    },
                ),
            )
        };
        layout::page(
            cx,
            tr("nav.admin_banks"),
            new_bank,
            div().max_w(px(900.)).child(content),
        )
    }
}

/// A bank: details, its accounts, its CSV formats (RUST/20).
pub struct AdminBankDetailPage {
    id: BankId,
    _data: Subscription,
}

impl AdminBankDetailPage {
    pub fn new(id: BankId, cx: &mut Context<Self>) -> Self {
        AdminBankDetailPage {
            id,
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }

    fn render_accounts(&self, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let accounts: Vec<&paraige_core::model::Account> = snapshot
            .accounts
            .iter()
            .filter(|account| account.bank_id == Some(self.id))
            .collect();
        let ids: Vec<AccountId> = accounts.iter().map(|account| account.id).collect();
        let rows: Vec<Vec<AnyElement>> = accounts
            .iter()
            .map(|account| {
                vec![
                    text(account.name.clone()),
                    muted(cx, owners_label(&snapshot, &account.owners, locale(cx))),
                    muted(cx, account.iban.clone().unwrap_or_default()),
                ]
            })
            .collect();
        let body = if rows.is_empty() {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("admin.no_accounts"))
        } else {
            mini_table_clickable(
                cx,
                "bank-account-row",
                &[
                    flex_col(tr("admin.account_name")),
                    text_col(tr("admin.owners"), 220.),
                    text_col(tr("admin.iban"), 260.),
                ],
                rows,
                move |index, _, cx| {
                    app_state::navigate_to(Route::AdminAccountDetail { id: ids[index] }, cx)
                },
            )
        };
        layout::card(cx, Some(tr("nav.admin_accounts")), body)
    }
}

impl Render for AdminBankDetailPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let Some(bank) = snapshot.bank(self.id).cloned() else {
            // Deleted (or not loaded yet).
            return layout::page(
                cx,
                tr("nav.admin_bank_detail"),
                div(),
                feedback::empty_state(cx, IconName::Building2, tr("admin.not_found"), "", None),
            );
        };
        let id = self.id;
        let edit = Button::new("edit-bank")
            .label(tr("admin.edit"))
            .small()
            .on_click(move |_, window, cx| BankForm::open(Some(id), window, cx));
        let back = Button::new("back-banks")
            .label(tr("nav.admin_banks"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminBanks, cx));
        let details = layout::card(
            cx,
            Some(tr("admin.details")),
            h_flex()
                .gap_8()
                .text_sm()
                .child(field(cx, tr("admin.bank_name"), bank.name.clone()))
                .child(field(
                    cx,
                    tr("admin.country"),
                    bank.country_code.clone().unwrap_or_else(|| "—".into()),
                )),
        );
        let accounts = self.render_accounts(cx);
        let formats = crate::pages::csv_format::render_formats_card(self.id, cx);
        layout::page(
            cx,
            bank.name.clone(),
            h_flex().gap_2().child(back).child(edit),
            v_flex()
                .gap_4()
                .child(details)
                .child(accounts)
                .child(formats),
        )
    }
}

/// "LABEL" above its value.
pub fn field(cx: &App, label: SharedString, value: impl Into<SharedString>) -> Div {
    v_flex()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label.to_uppercase()),
        )
        .child(div().child(value.into()))
}
