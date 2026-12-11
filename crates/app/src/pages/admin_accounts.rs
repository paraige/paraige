//! Administration › Comptes: accounts grouped by owner (a joint account in each of its owners'
//! groups, with the share), new account, option to show the closed ones (RUST/13).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div,
};
use paraige_core::analytics::valuation;
use paraige_core::ids::AccountId;
use paraige_core::ownership::{Share, share_of_owner};
use paraige_core::text::search_key;
use paraige_core::{dates, format};

use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::AccountForm;
use crate::ui::mini_table::{flex_col, mini_table_clickable, num_col, text_col};
use crate::ui::values::{self, BadgeKind};
use crate::ui::{feedback, layout, locale};

pub struct AdminAccountsPage {
    show_closed: bool,
    _data: Subscription,
}

impl AdminAccountsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminAccountsPage {
            show_closed: false,
            _data: cx.observe_global::<AppData>(|_, cx| cx.notify()),
        }
    }
}

impl Render for AdminAccountsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let today = dates::today();
        let locale = locale(cx);
        let actions = h_flex()
            .gap_4()
            .child(
                Checkbox::new("show-closed")
                    .label(tr("admin.show_closed"))
                    .checked(self.show_closed)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.show_closed = *checked;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("new-account")
                    .label(tr("admin.account_new"))
                    .icon(IconName::Plus)
                    .primary()
                    .small()
                    .on_click(|_, window, cx| AccountForm::open(None, None, window, cx)),
            );

        let mut groups = v_flex().gap_4();
        for owner in &snapshot.owners {
            let mut accounts: Vec<(&paraige_core::model::Account, Share)> = snapshot
                .accounts
                .iter()
                .filter(|account| self.show_closed || account.is_open_at(today))
                .filter_map(|account| {
                    share_of_owner(&account.owners, owner.id).map(|share| (account, share))
                })
                .collect();
            accounts.sort_by_key(|(account, _)| search_key(&account.name));
            let ids: Vec<AccountId> = accounts.iter().map(|(account, _)| account.id).collect();
            let rows: Vec<Vec<AnyElement>> = accounts
                .iter()
                .map(|(account, share)| {
                    let mut name = h_flex()
                        .gap_2()
                        .min_w_0()
                        .child(div().truncate().child(account.name.clone()));
                    if *share != Share::FULL {
                        name = name.child(div().text_color(cx.theme().muted_foreground).child(
                            format!(
                                "· {}",
                                format::percent(f64::from(share.basis_points()) / 100., 0, locale)
                            ),
                        ));
                    }
                    if account.blocked_until.is_some_and(|until| until > today) {
                        name = name.child(
                            Icon::new(IconName::Lock)
                                .xsmall()
                                .text_color(cx.theme().muted_foreground),
                        );
                    }
                    if !account.is_open_at(today) {
                        name = name.child(values::badge(tr("admin.closed"), BadgeKind::Neutral));
                    }
                    let bank = account
                        .bank_id
                        .and_then(|id| snapshot.bank(id))
                        .map(|bank| bank.name.clone())
                        .unwrap_or_default();
                    let balance = valuation::latest_balance_at(&snapshot, account.id, today);
                    // An account holding assets is worth them (RUST/33).
                    let holdings = snapshot
                        .holds_assets(account.id)
                        .then(|| valuation::holdings_at(&snapshot, account.id, today, None));
                    let last = match (holdings, balance) {
                        (Some(holdings), _) => h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr("accounts.assets_value")),
                            )
                            .child(values::money(cx, holdings)),
                        (None, balance) => match balance {
                            Some(point) => h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format::date(point.date, locale)),
                                )
                                .child(values::money_converted(
                                    cx,
                                    point.amount,
                                    &account.currency,
                                    snapshot.convert(point.amount, &account.currency, today),
                                    false,
                                )),
                            None => h_flex().justify_end().child("—"),
                        },
                    };
                    vec![
                        name.into_any_element(),
                        muted(cx, tr(account.account_type.i18n_key())),
                        muted(cx, bank),
                        muted(cx, account.iban.clone().unwrap_or_default()),
                        last.into_any_element(),
                    ]
                })
                .collect();
            let owner_id = owner.id;
            let add = Button::new(("add-account", owner.id as usize))
                .label(tr("admin.account_add"))
                .icon(IconName::Plus)
                .ghost()
                .small()
                .on_click(move |_, window, cx| AccountForm::open(None, Some(owner_id), window, cx));
            let body = if rows.is_empty() {
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("admin.no_accounts"))
            } else {
                mini_table_clickable(
                    cx,
                    // One table per owner: row ids unique per table.
                    format!("account-row-{}", owner.id),
                    &[
                        flex_col(tr("admin.account_name")),
                        text_col(tr("admin.account_type"), 180.),
                        text_col(tr("admin.bank"), 140.),
                        text_col(tr("admin.iban"), 250.),
                        num_col(tr("admin.last_balance"), 210.),
                    ],
                    rows,
                    move |index, _, cx| {
                        app_state::navigate_to(Route::AdminAccountDetail { id: ids[index] }, cx)
                    },
                )
            };
            groups = groups.child(layout::card(
                cx,
                None,
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(layout::section_title(cx, owner.display_name.clone()))
                            .child(add),
                    )
                    .child(body),
            ));
        }
        let content = if snapshot.owners.is_empty() {
            feedback::empty_state(
                cx,
                IconName::Wallet,
                tr("admin.accounts_empty"),
                tr("admin.accounts_empty_text"),
                None,
            )
            .into_any_element()
        } else {
            groups.into_any_element()
        };
        layout::page(cx, tr("nav.admin_accounts"), actions, content)
    }
}

fn muted(cx: &App, value: impl Into<gpui_kit::SharedString>) -> AnyElement {
    div()
        .w_full()
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(value.into())
        .into_any_element()
}
