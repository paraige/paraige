//! Account page: details and actions (edit, close / reopen, delete), add a balance, chart of
//! the balances, history with multiple deletion and clean-up of consecutive duplicates, last
//! transactions (RUST/13).

use std::collections::BTreeSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use paraige_core::admin;
use paraige_core::analytics::tx_query::TxFilter;
use paraige_core::analytics::valuation;
use paraige_core::ids::{AccountId, TxId};
use paraige_core::model::{Account, AccountType, Asset, BalancePoint, BalanceSource};
use paraige_core::{Date, Decimal, Money, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::pages::admin_forms::{AccountForm, date_input, delete_button, note, picked_date};
use crate::ui::forms::{self, owners_label};
use crate::ui::mini_table::{flex_col, mini_table, num_col};
use crate::ui::table::{Cell, ColumnDef, SimpleTable};
use crate::ui::tx_list::{TxList, TxListOptions};
use crate::ui::values::{self, BadgeKind};
use crate::ui::{charts, feedback, layout, locale, palette};

/// Last transactions shown on the page.
const LAST_TXS: usize = 100;
/// Height of one table row, to size the tables to their content.
const ROW_HEIGHT: f32 = 33.;

pub struct AdminAccountDetailPage {
    id: AccountId,
    key: ViewKey,
    balance_date: Entity<DatePickerState>,
    balance_amount: Entity<InputState>,
    amount_error: Option<SharedString>,
    history: Entity<TableState<SimpleTable>>,
    /// Date of each history row (most recent first).
    history_dates: Vec<Date>,
    /// Selected history rows.
    selection: BTreeSet<usize>,
    txs: Entity<TableState<TxList>>,
    tx_count: usize,
    _subscriptions: Vec<Subscription>,
}

impl AdminAccountDetailPage {
    pub fn new(id: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let balance_date = date_input(Some(dates::today()), window, cx);
        let example = format::amount_example(locale(cx));
        let balance_amount = cx.new(|cx| InputState::new(window, cx).placeholder(example));
        let page = cx.entity().downgrade();
        let history = history_table(page, window, cx);
        let txs = TxList::new(TxListOptions {
            show_account: false,
            show_owners: false,
            selectable: false,
            show_total_footer: false,
        })
        .into_state(window, cx);
        let subscriptions = vec![
            cx.observe_global_in::<AppData>(window, |this: &mut Self, window, cx| {
                if app_state::view_key(cx) != this.key {
                    this.key = app_state::view_key(cx);
                    // Rebuilt: the column titles follow the language.
                    this.history = history_table(cx.entity().downgrade(), window, cx);
                    this.refresh(cx);
                }
                cx.notify();
            }),
            // The "already recorded" warning follows the chosen date.
            cx.subscribe(&balance_date, |_, _, _: &DatePickerEvent, cx| cx.notify()),
            cx.subscribe(&balance_amount, |this, _, _: &InputEvent, cx| {
                this.amount_error = None;
                cx.notify();
            }),
        ];
        let mut page = AdminAccountDetailPage {
            id,
            key: app_state::view_key(cx),
            balance_date,
            balance_amount,
            amount_error: None,
            history,
            history_dates: Vec::new(),
            selection: BTreeSet::new(),
            txs,
            tx_count: 0,
            _subscriptions: subscriptions,
        };
        page.refresh(cx);
        page
    }

    /// Rebuilds the history and the last transactions from the snapshot.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut points: Vec<BalancePoint> = snapshot.balances_of(self.id).to_vec();
        points.reverse(); // most recent first
        let currency = snapshot
            .account(self.id)
            .map_or_else(|| "EUR".to_string(), |account| account.currency.clone());
        self.history_dates = points.iter().map(|point| point.date).collect();
        let rows: Vec<Vec<Cell>> = points
            .iter()
            .map(|point| {
                let batch = point.import_batch_id.map(|id| {
                    snapshot
                        .import_batches
                        .iter()
                        .find(|batch| batch.id == id)
                        .and_then(|batch| batch.file_name.clone())
                        .unwrap_or_else(|| format!("#{id}"))
                });
                vec![
                    Cell::Date(point.date),
                    Cell::MoneyConverted {
                        native: point.amount,
                        currency: currency.clone().into(),
                        value: snapshot.convert(point.amount, &currency, point.date),
                        signed: false,
                    },
                    Cell::Muted(tr(point.source.i18n_key())),
                    Cell::Muted(batch.unwrap_or_default().into()),
                ]
            })
            .collect();
        self.selection.clear();
        self.history.update(cx, |state, cx| {
            state.delegate_mut().set_rows(rows, None);
            state.refresh(cx);
        });

        let ids: Vec<TxId> = snapshot
            .txs
            .all()
            .iter()
            .rev()
            .filter(|tx| tx.account_id == self.id)
            .take(LAST_TXS)
            .map(|tx| tx.id)
            .collect();
        self.tx_count = ids.len();
        self.txs.update(cx, |state, cx| {
            state.delegate_mut().set_rows(snapshot.clone(), ids, None);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn select_duplicates(&mut self, cx: &mut Context<Self>) {
        let snapshot = app_state::data(cx).snapshot.clone();
        let duplicates: BTreeSet<Date> =
            admin::consecutive_duplicate_balances(snapshot.balances_of(self.id))
                .into_iter()
                .collect();
        let selection: BTreeSet<usize> = self
            .history_dates
            .iter()
            .enumerate()
            .filter(|(_, date)| duplicates.contains(date))
            .map(|(index, _)| index)
            .collect();
        if selection.is_empty() {
            feedback::notify_success(cx, tr("admin.no_duplicates"));
        }
        self.history.update(cx, |state, cx| {
            state.delegate_mut().set_selection(selection.clone());
            cx.notify();
        });
        self.selection = selection;
        cx.notify();
    }

    fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dates: Vec<Date> = self
            .selection
            .iter()
            .filter_map(|&index| self.history_dates.get(index).copied())
            .collect();
        let id = self.id;
        let message =
            rust_i18n::t!("admin.balances_delete_message", count = dates.len()).into_owned();
        feedback::confirm_dialog(
            window,
            cx,
            tr("admin.balances_delete_title"),
            message,
            tr("admin.delete"),
            true,
            move |_, cx| {
                let dates = dates.clone();
                app_state::run_write_then(
                    cx,
                    tr("admin.delete_failed"),
                    move |db| {
                        db.write(|conn| paraige_store::balances::delete_many(conn, id, &dates))
                    },
                    |count, cx| {
                        let message =
                            rust_i18n::t!("admin.balances_deleted", count = count).into_owned();
                        feedback::notify_success(cx, message);
                    },
                );
            },
        );
    }

    fn save_balance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(date) = picked_date(&self.balance_date, cx) else {
            self.amount_error = Some(tr("admin.error.date_required"));
            cx.notify();
            return;
        };
        let amount = match Money::parse_user_input(&self.balance_amount.read(cx).value()) {
            Ok(amount) => amount,
            Err(error) => {
                self.amount_error = Some(tr(error.i18n_key()));
                cx.notify();
                return;
            }
        };
        let point = BalancePoint {
            account_id: self.id,
            date,
            amount,
            source: BalanceSource::Manual,
            import_batch_id: None,
        };
        let amount_input = self.balance_amount.clone();
        let window_handle = window.window_handle();
        app_state::run_write_then(
            cx,
            tr("admin.save_failed"),
            move |db| db.write(|conn| paraige_store::balances::upsert(conn, &point)),
            move |_, cx| {
                feedback::notify_success(cx, tr("admin.balance_saved"));
                let _ = window_handle.update(cx, |_, window, cx| {
                    amount_input.update(cx, |input, cx| input.set_value("", window, cx));
                });
            },
        );
    }

    /// Closes the account today, or reopens it.
    fn toggle_closed(account: Account, window: &mut Window, cx: &mut App) {
        let closing = account.closed_on.is_none();
        let (title, label) = if closing {
            (tr("admin.close_title"), tr("admin.close"))
        } else {
            (tr("admin.reopen_title"), tr("admin.reopen"))
        };
        let message = if closing {
            rust_i18n::t!(
                "admin.close_message",
                date = format::date(dates::today(), locale(cx))
            )
            .into_owned()
        } else {
            tr("admin.reopen_message").to_string()
        };
        feedback::confirm_dialog(window, cx, title, message, label, false, move |_, cx| {
            let mut account = account.clone();
            account.closed_on = closing.then(dates::today);
            app_state::run_write(cx, tr("admin.save_failed"), move |db| {
                db.write(|conn| paraige_store::accounts::update(conn, &account))
            });
        });
    }

    /// `delete_blocked`: why the account cannot be deleted, shown under the details.
    fn render_details(
        &self,
        account: &Account,
        delete_blocked: Option<SharedString>,
        cx: &App,
    ) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let locale = locale(cx);
        let today = dates::today();
        let date_or_dash = |date: Option<Date>| {
            date.map_or_else(|| "—".to_string(), |date| format::date(date, locale))
        };
        let bank: AnyElement = match account.bank_id.and_then(|id| snapshot.bank(id)) {
            Some(bank) => {
                let id = bank.id;
                values::link("bank-link", bank.name.clone(), cx, move |_, _, cx| {
                    app_state::navigate_to(Route::AdminBankDetail { id }, cx)
                })
            }
            None => div().child("—").into_any_element(),
        };
        let last =
            paraige_core::analytics::valuation::latest_balance_at(&snapshot, account.id, today);
        let mut blocked = h_flex().child(date_or_dash(account.blocked_until));
        if account.blocked_until.is_some_and(|until| until > today) {
            blocked = h_flex().child(values::badge(
                rust_i18n::t!(
                    "accounts.blocked_until",
                    date = date_or_dash(account.blocked_until)
                )
                .into_owned(),
                BadgeKind::Warning,
            ));
        }
        let cell = |label: &str, value: AnyElement| {
            v_flex()
                .gap_0p5()
                .min_w(px(150.))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(label).to_uppercase()),
                )
                .child(value)
        };
        let text = |value: String| div().child(value).into_any_element();
        let grid = h_flex()
            .flex_wrap()
            .gap_x_8()
            .gap_y_4()
            .text_sm()
            .child(cell(
                "admin.account_type",
                text(tr(account.account_type.i18n_key()).to_string()),
            ))
            .child(cell(
                "admin.owners",
                text(owners_label(&snapshot, &account.owners, locale)),
            ))
            .child(cell("admin.bank", bank))
            .child(cell(
                "admin.iban",
                text(account.iban.clone().unwrap_or_else(|| "—".into())),
            ))
            .child(cell("admin.currency", text(account.currency.clone())))
            .child(cell(
                "admin.rate",
                text(format::percent(
                    (account.interest_rate * Decimal::ONE_HUNDRED)
                        .try_into()
                        .unwrap_or(0.),
                    2,
                    locale,
                )),
            ))
            .child(cell(
                "admin.opened_on",
                text(date_or_dash(account.opened_on)),
            ))
            .child(cell(
                "admin.closed_on",
                text(date_or_dash(account.closed_on)),
            ))
            .child(cell("admin.blocked_until", blocked.into_any_element()))
            .child(cell(
                "admin.last_balance",
                match last {
                    Some(point) => h_flex()
                        .gap_2()
                        .child(values::money_converted(
                            cx,
                            point.amount,
                            &account.currency,
                            snapshot.convert(point.amount, &account.currency, today),
                            false,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format::date(point.date, locale)),
                        )
                        .into_any_element(),
                    None => text("—".into()),
                },
            ));
        let mut body = v_flex().gap_4().child(grid);
        if let Some(reason) = delete_blocked {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(reason),
            );
        }
        layout::card(cx, Some(tr("admin.details")), body)
    }

    fn render_add_balance(&self, cx: &mut Context<Self>) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut form = v_flex().gap_2().child(
            h_flex()
                .gap_3()
                .items_end()
                .child(div().w(px(170.)).child(forms::form_row(
                    cx,
                    tr("admin.date"),
                    DatePicker::new(&self.balance_date),
                    None,
                )))
                .child(div().w(px(170.)).child(forms::form_row(
                    cx,
                    tr("admin.amount"),
                    Input::new(&self.balance_amount),
                    None,
                )))
                .child(
                    Button::new("save-balance")
                        .label(tr("common.save"))
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| this.save_balance(window, cx))),
                ),
        );
        if let Some(error) = &self.amount_error {
            form = form.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        if let Some(date) = picked_date(&self.balance_date, cx)
            && admin::balance_exists(&snapshot, self.id, date)
        {
            let warning = rust_i18n::t!(
                "admin.balance_exists",
                date = format::date(date, locale(cx))
            )
            .into_owned();
            form = form.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child(warning),
            );
        }
        layout::card(cx, Some(tr("admin.add_balance")), form)
    }

    fn render_chart(&self, cx: &App) -> Div {
        let snapshot = app_state::data(cx).snapshot.clone();
        let points = snapshot.balances_of(self.id);
        let body = if points.len() < 2 {
            div()
                .py_8()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("common.no_data"))
        } else {
            let dates: Vec<Date> = points.iter().map(|point| point.date).collect();
            let values: Vec<f64> = points.iter().map(|point| point.amount.to_f64()).collect();
            charts::line(
                cx,
                "account-balances",
                &dates,
                &values,
                palette::series(0, cx),
            )
        };
        layout::card(cx, Some(tr("admin.balances_chart")), body)
    }

    fn render_history(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.history_dates.len();
        let height = ((rows.min(12) + 1) as f32 * ROW_HEIGHT + 8.).max(140.);
        let selected = self.selection.len();
        let delete_label = rust_i18n::t!("admin.delete_selection", count = selected).into_owned();
        let header =
            h_flex()
                .justify_between()
                .child(layout::section_title(cx, tr("admin.balances_history")))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("select-duplicates")
                                .label(tr("admin.select_duplicates"))
                                .ghost()
                                .small()
                                .disabled(rows < 2)
                                .on_click(cx.listener(|this, _, _, cx| this.select_duplicates(cx))),
                        )
                        .child(
                            Button::new("delete-balances")
                                .label(delete_label)
                                .icon(IconName::X)
                                .danger()
                                .small()
                                .disabled(selected == 0)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.delete_selection(window, cx)
                                })),
                        ),
                );
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(header)
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("admin.history_help")),
                )
                .child(div().h(px(height)).child(DataTable::new(&self.history))),
        )
    }

    fn render_last_txs(&self, cx: &App) -> Div {
        let id = self.id;
        let all = Button::new("all-txs")
            .label(tr("admin.all_account_txs"))
            .ghost()
            .small()
            .on_click(move |_, _, cx| {
                let filter = TxFilter {
                    account: Some(id),
                    ..TxFilter::default()
                };
                app_state::navigate_to(
                    Route::Transactions {
                        filter: Some(filter),
                    },
                    cx,
                )
            });
        let height = ((self.tx_count.min(12) + 1) as f32 * ROW_HEIGHT + 8.).max(140.);
        layout::card(
            cx,
            None,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .justify_between()
                        .child(layout::section_title(cx, tr("admin.last_txs")))
                        .child(all),
                )
                .child(div().h(px(height)).child(DataTable::new(&self.txs))),
        )
    }
}

impl Render for AdminAccountDetailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = app_state::data(cx).snapshot.clone();
        let back = Button::new("back-accounts")
            .label(tr("nav.admin_accounts"))
            .icon(IconName::ChevronLeft)
            .ghost()
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminAccounts, cx));
        let Some(account) = snapshot.account(self.id).cloned() else {
            return layout::page(
                cx,
                tr("nav.admin_account_detail"),
                back,
                feedback::empty_state(cx, IconName::Wallet, tr("admin.not_found"), "", None),
            );
        };
        let id = self.id;
        let usage = admin::account_usage(&snapshot, id);
        let reason = (!usage.can_delete()).then(|| {
            rust_i18n::t!(
                "admin.account_in_use",
                txs = usage.txs,
                balances = usage.balances
            )
            .into_owned()
            .into()
        });
        let delete = delete_button(cx, None, reason.is_some(), move |window, cx| {
            feedback::confirm_dialog(
                window,
                cx,
                tr("admin.account_delete_title"),
                tr("admin.delete_message"),
                tr("admin.delete"),
                true,
                move |_, cx| {
                    app_state::run_write_then(
                        cx,
                        tr("admin.delete_failed"),
                        move |db| db.write(|conn| paraige_store::accounts::delete(conn, id)),
                        |_, cx| app_state::navigate_to(Route::AdminAccounts, cx),
                    );
                },
            );
        });
        let closing_label = if account.closed_on.is_some() {
            tr("admin.reopen")
        } else {
            tr("admin.close")
        };
        let account_for_close = account.clone();
        let actions = h_flex()
            .gap_2()
            .items_start()
            .child(back)
            .child(
                Button::new("edit-account")
                    .label(tr("admin.edit"))
                    .small()
                    .on_click(move |_, window, cx| AccountForm::open(Some(id), None, window, cx)),
            )
            .child(
                Button::new("close-account")
                    .label(closing_label)
                    .small()
                    .on_click(move |_, window, cx| {
                        Self::toggle_closed(account_for_close.clone(), window, cx)
                    }),
            )
            .child(delete);
        let mut title = account.name.clone();
        if account.closed_on.is_some() {
            title = format!("{title} ({})", tr("admin.closed"));
        }
        let details = self.render_details(&account, reason, cx);
        let holdings = render_holdings(&account, cx);
        let add_balance = self.render_add_balance(cx);
        let chart = self.render_chart(cx);
        let history = self.render_history(cx);
        let last_txs = self.render_last_txs(cx);
        layout::page(
            cx,
            title,
            actions,
            v_flex()
                .gap_4()
                .child(details)
                .children(
                    (account.account_type == AccountType::Card)
                        .then(|| crate::ui::help::deferred_card_note(cx, "account-card-help"))
                        .flatten(),
                )
                .children(holdings)
                .children(crate::bank_sync::account_block(id, cx))
                .child(layout::grid2_weighted(window, add_balance, chart, 2., 3.))
                .child(history)
                .child(last_txs),
        )
    }
}

/// An account holding assets (RUST/33): the assets and what they are worth, against the balance
/// given by the bank on its day. A brokerage account without any: how to attach them.
fn render_holdings(account: &Account, cx: &App) -> Option<Div> {
    let snapshot = app_state::data(cx).snapshot.clone();
    let locale = locale(cx);
    let today = dates::today();
    let muted = cx.theme().muted_foreground;
    if !snapshot.holds_assets(account.id) {
        return (account.account_type == AccountType::Brokerage).then(|| {
            layout::card(
                cx,
                Some(tr("account_assets.title")),
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(tr("account_assets.none")),
            )
        });
    }
    let assets: Vec<&Asset> = snapshot.assets_in(account.id).collect();
    let rows: Vec<Vec<AnyElement>> = assets
        .iter()
        .map(|asset| {
            let position = valuation::position_at(&snapshot, asset, today, None);
            let id = asset.id;
            let quantity = position.as_ref().map_or_else(
                || "—".to_string(),
                |p| format::decimal(p.quantity, 6, locale),
            );
            let price = position
                .as_ref()
                .and_then(|p| p.price)
                .map_or_else(|| "—".to_string(), |price| format::price(price, 4, locale));
            vec![
                values::link(
                    SharedString::from(format!("account-asset-{id}")),
                    asset.label.clone(),
                    cx,
                    move |_, _, cx| {
                        app_state::navigate_to(
                            Route::AdminAssetDetail {
                                asset_id: id,
                                owner: None,
                            },
                            cx,
                        )
                    },
                ),
                div().child(quantity).into_any_element(),
                div().child(price).into_any_element(),
                values::money(cx, position.map_or(Money::ZERO, |p| p.value)).into_any_element(),
            ]
        })
        .collect();
    let holdings = valuation::holdings_at(&snapshot, account.id, today, None);
    let table = mini_table(
        cx,
        &[
            flex_col(tr("account_assets.asset")),
            num_col(tr("asset.quantity"), 120.),
            num_col(tr("asset.last_price"), 120.),
            num_col(tr("asset.value"), 130.),
        ],
        rows,
        Some(vec![
            div().child(tr("common.total")).into_any_element(),
            div().into_any_element(),
            div().into_any_element(),
            values::money(cx, holdings).into_any_element(),
        ]),
    );
    let comparison = match valuation::bank_comparison(&snapshot, account.id, today, None) {
        Some(bank) if bank.differs() => note(
            cx,
            rust_i18n::t!(
                "account_assets.bank",
                date = format::date(bank.as_of, locale),
                balance = format::money(bank.balance, locale),
                holdings = format::money(bank.holdings, locale),
                gap = format::money_signed(bank.gap(), locale)
            )
            .into_owned(),
            true,
        ),
        Some(bank) => note(
            cx,
            rust_i18n::t!(
                "account_assets.bank_same",
                date = format::date(bank.as_of, locale),
                balance = format::money(bank.balance, locale)
            )
            .into_owned(),
            false,
        ),
        None => note(cx, tr("account_assets.no_bank"), false),
    };
    Some(layout::card(
        cx,
        Some(tr("account_assets.title")),
        v_flex().gap_3().child(table).child(comparison).child(note(
            cx,
            tr("account_assets.help"),
            false,
        )),
    ))
}

/// History table: Date | Montant | Source | Lot d'import, multiple selection.
fn history_table(
    page: gpui_kit::WeakEntity<AdminAccountDetailPage>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TableState<SimpleTable>> {
    SimpleTable::new(
        vec![
            ColumnDef::text("date", tr("admin.date"), 130.),
            ColumnDef::number("amount", tr("admin.amount"), 150.),
            ColumnDef::text("source", tr("admin.source"), 160.),
            ColumnDef::text("batch", tr("admin.import_batch"), 360.),
        ],
        Vec::new(),
    )
    .empty_message(tr("admin.no_balances"))
    .selectable(move |selection, _, cx| {
        let selection = selection.clone();
        let _ = page.update(cx, |this, cx| {
            this.selection = selection;
            cx.notify();
        });
    })
    .into_state(window, cx)
}
