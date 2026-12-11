//! Home: net worth today = what is owned (gross) − debts, with the breakdown by type
//! and an owner filter (RUST/07-accueil.md).

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use paraige_core::analytics::accounts::AccountsFilter;
use paraige_core::analytics::assets::AssetsFilter;
use paraige_core::analytics::home::{self, DebtRow, HomeView};
use paraige_core::analytics::valuation::{self, BreakdownKey};
use paraige_core::ownership::Holder;
use paraige_core::{Money, dates, format};

use crate::app_state::{self, AppData, ViewKey};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::charts::{self, Item};
use crate::ui::{feedback, filters, forms, kpi, layout, locale, palette, values};

pub struct HomePage {
    owner: Option<Holder>,
    /// The owner filter was changed on the page: it no longer follows the default choice.
    owner_chosen: bool,
    view: HomeView,
    /// Types owned by anyone, in stable order: a type's color is its position here, so that
    /// it does not change with the owner filter (and 8 types get 8 distinct colors).
    color_keys: Vec<BreakdownKey>,
    /// Data and language the cached content was built with.
    key: ViewKey,
    _data: Subscription,
    /// The alerts banner follows the alerts.
    _alerts: Subscription,
    /// Tab of the wealth card: everything owned, or the financial part only.
    financial: bool,
    /// "Patrimoine financier": the accounts and assets below each type.
    financial_details: bool,
    /// First launch (no owner or no account), created when first shown.
    welcome: Option<Entity<super::welcome::Welcome>>,
}

impl HomePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut page = HomePage {
            owner: crate::ui::filters::default_holder(cx),
            owner_chosen: false,
            view: home::home_view(&app_state::data(cx).snapshot, None, dates::today()),
            color_keys: Vec::new(),
            key: app_state::view_key(cx),
            _data: cx.observe_global::<AppData>(|this: &mut HomePage, cx| {
                if app_state::view_key(cx) != this.key {
                    this.refresh(cx);
                }
                cx.notify();
            }),
            _alerts: cx.observe_global::<crate::alerts_state::AlertsState>(|_, cx| cx.notify()),
            financial: false,
            financial_details: false,
            welcome: None,
        };
        page.refresh(cx);
        page
    }

    /// Recomputes the view model (new snapshot or filter change).
    fn refresh(&mut self, cx: &mut Context<Self>) {
        // Until changed on the page, the filter follows the default choice: the page may have
        // opened before the data was loaded (Home, at start).
        if !self.owner_chosen {
            self.owner = crate::ui::filters::default_holder(cx);
        }
        let data = app_state::data(cx);
        // An owner that no longer exists falls back to "all".
        if self
            .owner
            .is_some_and(|owner| data.snapshot.holder_name(owner).is_none())
        {
            self.owner = None;
        }
        self.view = home::home_view(&data.snapshot, self.owner, dates::today());
        let mut keys: Vec<BreakdownKey> =
            valuation::gross_breakdown(&data.snapshot, dates::today(), None)
                .into_iter()
                .map(|row| row.key)
                .collect();
        keys.sort_by_key(|key| key.stable_index());
        self.color_keys = keys;
        self.key = app_state::view_key(cx);
    }

    /// Home › "Patrimoine financier", with the owner filter and the settings of the moment.
    fn financial_view(&self, cx: &App) -> paraige_core::analytics::financial::FinancialView {
        let not_available = app_state::settings(cx).not_available_keys();
        paraige_core::analytics::financial::financial_view(
            &app_state::data(cx).snapshot,
            dates::today(),
            self.owner,
            &not_available,
        )
    }

    /// Color index of a type: its position among the types owned by anyone.
    fn color_index(&self, key: BreakdownKey) -> usize {
        self.color_keys
            .iter()
            .position(|candidate| *candidate == key)
            .unwrap_or_else(|| key.stable_index())
    }

    fn render_kpis(&self, cx: &App) -> Div {
        let worth = &self.view.net_worth;
        kpi::kpi_row([
            kpi::hero_tile(cx, tr("home.net_worth"), worth.net, None),
            kpi::kpi_tile(cx, tr("home.gross"), worth.gross, None),
            kpi::kpi_tile(cx, tr("home.debts"), worth.debts(), None),
        ])
    }

    /// Owned assets by type, gross total, debts, net total. Rows open the matching page.
    fn render_wealth(&self, cx: &App) -> Div {
        let worth = &self.view.net_worth;
        let snapshot = app_state::data(cx).snapshot.clone();
        let mut table =
            v_flex()
                .gap_0p5()
                .child(section_header(cx, tr("home.section_assets"), true));

        for (index, row) in self.view.asset_rows.iter().enumerate() {
            let share = percent_of(row.value, worth.gross);
            let target = match row.key {
                BreakdownKey::Asset(asset_type) => Route::assets(AssetsFilter {
                    asset_type: Some(asset_type),
                    owner: self.owner,
                }),
                BreakdownKey::Account(account_type) => Route::accounts(AccountsFilter {
                    account_type: Some(account_type),
                    owner: self.owner,
                }),
                BreakdownKey::Loans => Route::accounts(AccountsFilter::default()),
            };
            table = table.child(line(
                cx,
                ("asset-row", index),
                tr(row.key.i18n_key()),
                values::money(cx, row.value),
                Some(format::percent(share, 0, locale(cx)).into()),
                Some(target),
            ));
        }
        table = table.child(total_line(
            cx,
            tr("home.gross"),
            values::money(cx, worth.gross),
        ));

        if !self.view.debt_rows.is_empty() {
            table = table.child(section_header(cx, tr("home.section_debts"), false));
            for (index, row) in self.view.debt_rows.iter().enumerate() {
                let (label, target): (SharedString, Option<Route>) = match row {
                    DebtRow::Loan { loan_id, .. } => {
                        let loan = snapshot.loans.iter().find(|loan| loan.id == *loan_id);
                        let label = match loan {
                            Some(loan) if self.owner.is_none() => format!(
                                "{} · {}",
                                loan.name,
                                forms::owners_label(&snapshot, &loan.owners, locale(cx))
                            ),
                            Some(loan) => loan.name.clone(),
                            None => format!("#{loan_id}"),
                        };
                        // The loan page arrives with RUST/16.
                        (label.into(), None)
                    }
                    DebtRow::CardsAndOverdrafts { .. } => {
                        let all_types = AccountsFilter {
                            account_type: None,
                            owner: self.owner,
                        };
                        (
                            tr("home.cards_and_overdrafts"),
                            Some(Route::accounts(all_types)),
                        )
                    }
                };
                table = table.child(line(
                    cx,
                    ("debt-row", index),
                    label,
                    values::money_colored(cx, -row.amount()),
                    None,
                    target,
                ));
            }
            table = table.child(total_line(
                cx,
                tr("home.total_debts"),
                values::money_colored(cx, -worth.debts()),
            ));
        }

        table = table.child(
            total_line(
                cx,
                tr("home.net_worth"),
                values::money(cx, worth.net).font_weight(FontWeight::BOLD),
            )
            .text_lg(),
        );
        table
    }

    /// "Patrimoine | Patrimoine financier" above the wealth card's content.
    fn render_wealth_card(&self, cx: &mut Context<Self>) -> Div {
        let tabs = crate::ui::filters::segmented(
            "home-wealth-tab",
            vec![(false, tr("home.wealth")), (true, tr("home.financial"))],
            self.financial,
            cx.listener(|this, financial: &bool, _, cx| {
                this.financial = *financial;
                cx.notify();
            }),
        );
        let body = if self.financial {
            let view = self.financial_view(cx);
            super::home_financial::body(
                cx,
                &view,
                &|key| palette::series(self.color_index(key), cx),
                super::home_financial::Details {
                    shown: self.financial_details,
                    with_owners: self.owner.is_none()
                        && app_state::data(cx).snapshot.owners.len() > 1,
                },
            )
        } else {
            self.render_wealth(cx)
        };
        // "Détails": only where a type is made of several accounts or assets.
        let details = self
            .financial
            .then(|| self.financial_view(cx))
            .filter(|view| view.rows.iter().any(|row| row.items.len() > 1))
            .map(|_| {
                let (label, icon) = if self.financial_details {
                    (tr("home.financial_hide_details"), IconName::ChevronUp)
                } else {
                    (tr("home.financial_show_details"), IconName::ChevronDown)
                };
                Button::new("home-financial-details")
                    .label(label)
                    .icon(icon)
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.financial_details = !this.financial_details;
                        cx.notify();
                    }))
            });
        let header = h_flex().justify_between().child(tabs).children(details);
        layout::card(cx, None, v_flex().gap_3().child(header).child(body))
    }

    /// Ring chart of what is owned, colors stable per type.
    fn render_breakdown(&self, cx: &App) -> Div {
        if self.financial {
            let view = self.financial_view(cx);
            let items = super::home_financial::breakdown_items(&view, &|key| {
                palette::series(self.color_index(key), cx)
            });
            if items.is_empty() {
                return layout::card(cx, Some(tr("home.financial_breakdown")), div());
            }
            let body = v_flex()
                .gap_3()
                .child(charts::pie(cx, "home-financial-breakdown", items.clone()))
                .child(charts::legend(cx, &items, true));
            return layout::card(cx, Some(tr("home.financial_breakdown")), body);
        }
        let items: Vec<Item> = self
            .view
            .asset_rows
            .iter()
            .map(|row| Item {
                label: tr(row.key.i18n_key()),
                value: row.value.to_f64(),
                color: palette::series(self.color_index(row.key), cx),
            })
            .collect();
        let items = charts::group_others(items, cx);
        let body = if items.is_empty() {
            v_flex()
                .py_8()
                .items_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr("common.no_data"))
        } else {
            v_flex()
                .gap_3()
                .child(charts::pie(cx, "home-breakdown", items.clone()))
                .child(charts::legend(cx, &items, true))
        };
        layout::card(cx, Some(tr("home.breakdown")), body)
    }

    /// "⚠ 2 actifs sans cours", opens Admin › Assets.
    fn render_missing_prices(&self, cx: &App) -> Option<AnyElement> {
        let count = self.view.assets_without_price.len();
        if count == 0 {
            return None;
        }
        let text = rust_i18n::t!("home.assets_without_price", count = count).into_owned();
        Some(
            h_flex()
                .id("missing-prices")
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .text_color(cx.theme().warning)
                .hover(|style| style.bg(cx.theme().muted))
                .child(Icon::new(IconName::TriangleAlert).small())
                .child(text)
                .on_click(|_, _, cx| app_state::navigate_to(Route::AdminAssets, cx))
                .into_any_element(),
        )
    }

    /// First launch: nothing to show yet.
    /// Accounts exist but no transaction yet: the third step of the first launch.
    fn render_first_import(&self, cx: &App) -> Option<Div> {
        if !app_state::data(cx).snapshot.txs.is_empty() {
            return None;
        }
        let import = Button::new("home-first-import")
            .label(tr("welcome.import"))
            .icon(IconName::Upload)
            .small()
            .on_click(|_, _, cx| app_state::navigate_to(Route::Import, cx));
        Some(layout::card(
            cx,
            Some(tr("welcome.step_import")),
            h_flex()
                .gap_4()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr("welcome.import_help")),
                )
                .child(import),
        ))
    }
}

impl Render for HomePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let data = app_state::data(cx);
        let first_launch = data.snapshot.owners.is_empty() || data.snapshot.accounts.is_empty();
        let loading = data.loading;
        if first_launch {
            let body = if loading {
                feedback::skeleton_page().into_any_element()
            } else {
                self.welcome
                    .get_or_insert_with(|| cx.new(|cx| super::welcome::Welcome::new(window, cx)))
                    .clone()
                    .into_any_element()
            };
            return layout::page(cx, tr("nav.home"), div(), body);
        }

        let owner_filter = filters::owner_filter(
            cx,
            self.owner,
            cx.listener(|this, owner: &Option<Holder>, _, cx| {
                this.owner = *owner;
                this.owner_chosen = true;
                this.refresh(cx);
                cx.notify();
            }),
        );
        let kpis = self.render_kpis(cx);
        let wealth = self.render_wealth_card(cx);
        let breakdown = self.render_breakdown(cx);
        let missing_prices = self.render_missing_prices(cx);

        let content = v_flex()
            .gap_4()
            .children(alerts_banner(cx))
            .children(update_banner(cx))
            .children(self.render_first_import(cx))
            .child(kpis)
            .child(layout::grid2_weighted(window, wealth, breakdown, 3., 2.))
            .children(missing_prices);
        layout::page(cx, tr("nav.home"), owner_filter, content)
    }
}

/// "⚠ 3 alertes à traiter" when there is at least one warning or error; click → Alertes.
fn alerts_banner(cx: &App) -> Option<AnyElement> {
    let count = crate::alerts_state::state(cx).attention_count();
    if count == 0 {
        return None;
    }
    let hover = cx.theme().warning.opacity(0.2);
    Some(
        h_flex()
            .id("home-alerts")
            .gap_2()
            .items_center()
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .bg(cx.theme().warning.opacity(0.12))
            .hover(move |style| style.bg(hover))
            .text_sm()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .small()
                    .text_color(cx.theme().warning),
            )
            .child(rust_i18n::t!("alerts.banner", count = count).into_owned())
            .on_click(|_, _, cx| app_state::navigate_to(Route::AdminAlerts, cx))
            .into_any_element(),
    )
}

/// "Paraige 0.2.0 est disponible" with "Télécharger" and "Plus tard" (dismisses the alert of
/// this version), while the alert "update_available" is active.
fn update_banner(cx: &App) -> Option<AnyElement> {
    let (key, version) =
        crate::alerts_state::state(cx)
            .alerts
            .iter()
            .find_map(|alert| match &alert.kind {
                paraige_core::alerts::AlertKind::UpdateAvailable { version } => {
                    Some((alert.key.clone(), version.clone()))
                }
                _ => None,
            })?;
    Some(
        h_flex()
            .gap_2()
            .items_center()
            .px_3()
            .py_1p5()
            .rounded_md()
            .bg(cx.theme().info.opacity(0.12))
            .text_sm()
            .child(
                Icon::new(IconName::Info)
                    .small()
                    .text_color(cx.theme().info),
            )
            .child(
                div()
                    .flex_1()
                    .child(rust_i18n::t!("update.banner", version = version).into_owned()),
            )
            .child(
                Button::new("home-update-download")
                    .label(tr("update.download"))
                    .small()
                    .on_click(|_, _, cx| cx.open_url(&crate::update_check::release_url(cx))),
            )
            .child(
                Button::new("home-update-later")
                    .label(tr("update.later"))
                    .ghost()
                    .small()
                    .on_click(move |_, _, cx| crate::alerts_state::dismiss(&key, cx)),
            )
            .into_any_element(),
    )
}

/// Share of `part` in `total`, in percent (0 when the total is zero).
fn percent_of(part: Money, total: Money) -> f64 {
    if total.is_zero() {
        0.0
    } else {
        part.to_f64() / total.to_f64() * 100.0
    }
}

/// "ACTIFS" / "DETTES", with the column titles on the first one.
fn section_header(cx: &App, title: SharedString, with_columns: bool) -> Div {
    let mut header = h_flex()
        .pt_3()
        .pb_1()
        .px_2()
        .gap_4()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child(title.to_uppercase()));
    if with_columns {
        header = header
            .child(div().w_32().text_right().child(tr("common.amount")))
            .child(div().w_12().text_right().child("%"));
    }
    header
}

/// One row: label, amount, optional share; clickable when it leads somewhere.
fn line(
    cx: &App,
    id: (&'static str, usize),
    label: SharedString,
    amount: Div,
    share: Option<SharedString>,
    target: Option<Route>,
) -> AnyElement {
    let row = h_flex()
        .id(ElementId::NamedInteger(id.0.into(), id.1 as u64))
        .px_2()
        .py_1p5()
        .gap_4()
        .rounded_md()
        .text_sm()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(cx.theme().foreground)
                .child(label),
        )
        .child(amount.w_32())
        .child(
            div()
                .w_12()
                .text_right()
                .font_features(values::tabular_numbers())
                .text_color(cx.theme().muted_foreground)
                .child(share.unwrap_or_default()),
        );
    match target {
        Some(route) => row
            .cursor_pointer()
            .hover(|style| style.bg(cx.theme().muted))
            .on_click(move |_, _, cx| app_state::navigate_to(route.clone(), cx))
            .into_any_element(),
        None => row.into_any_element(),
    }
}

/// Bold total row, separated by a line.
fn total_line(cx: &App, label: SharedString, amount: Div) -> Div {
    h_flex()
        .mt_1()
        .px_2()
        .py_2()
        .gap_4()
        .border_t_1()
        .border_color(cx.theme().border)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().foreground)
        .child(div().flex_1().child(label))
        .child(amount.w_32())
        .child(div().w_12())
}
