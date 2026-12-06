//! Administration › Alertes (RUST/24-alertes.md): what needs an action, by severity, with
//! "Ouvrir" (go to the target) and "Ignorer"; the ignored ones can be shown again.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Div, ElementId, Hsla, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div,
};
use paraige_core::alerts::{Alert, AlertKind, AlertTarget, Severity};
use paraige_core::format;

use crate::alerts_state::{self, AlertsState};
use crate::app_state::{self, AppData};
use crate::i18n::tr;
use crate::nav::Route;
use crate::ui::{feedback, layout, locale, values};

/// The message of an alert, in the interface language.
pub fn alert_message(alert: &Alert, cx: &App) -> String {
    let snapshot = &app_state::data(cx).snapshot;
    let locale = locale(cx);
    let asset = |id| {
        snapshot
            .asset(id)
            .map(|asset| asset.label.clone())
            .unwrap_or_else(|| format!("#{id}"))
    };
    match &alert.kind {
        AlertKind::MissingPriceThisYear { asset_id, year } => rust_i18n::t!(
            "alerts.missing_price",
            asset = asset(*asset_id),
            year = year
        )
        .into_owned(),
        AlertKind::StalePrice {
            asset_id,
            last,
            days,
        } => rust_i18n::t!(
            "alerts.stale_price",
            asset = asset(*asset_id),
            date = values::date_text(cx, *last),
            days = days
        )
        .into_owned(),
        AlertKind::FetchError { asset_id, message } => rust_i18n::t!(
            "alerts.fetch_error",
            asset = asset(*asset_id),
            message = message
        )
        .into_owned(),
        AlertKind::StaleBalance { account_id, last } => {
            let account = snapshot.account_label(*account_id);
            match last {
                Some(date) => rust_i18n::t!(
                    "alerts.stale_balance",
                    account = account,
                    date = values::date_text(cx, *date)
                )
                .into_owned(),
                None => rust_i18n::t!("alerts.no_balance", account = account).into_owned(),
            }
        }
        AlertKind::UncategorizedTx { count } => {
            rust_i18n::t!("alerts.uncategorized", count = count).into_owned()
        }
        AlertKind::BudgetExceeded {
            category_id,
            month,
            actual,
            budget,
        } => rust_i18n::t!(
            "alerts.budget_exceeded",
            category = snapshot
                .category(*category_id)
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            month = format::month_label(*month, locale),
            actual = format::money(*actual, locale),
            budget = format::money(*budget, locale)
        )
        .into_owned(),
        AlertKind::NewFilesToImport { count } => {
            rust_i18n::t!("alerts.files_to_import", count = count).into_owned()
        }
        AlertKind::UpdateAvailable { version } => rust_i18n::t!(
            "alerts.update_available",
            version = version,
            current = paraige_core::version::CURRENT
        )
        .into_owned(),
        AlertKind::MissingFxRate { currency, since } => rust_i18n::t!(
            "alerts.missing_fx_rate",
            currency = currency,
            since = format::date(*since, locale)
        )
        .into_owned(),
        AlertKind::BankAuthExpiring {
            bank_id,
            until,
            days,
            ..
        } => {
            let bank = snapshot
                .bank(*bank_id)
                .map(|bank| bank.name.clone())
                .unwrap_or_default();
            let date = format::date(*until, locale);
            if *days <= 0 {
                rust_i18n::t!("alerts.eb_expired", bank = bank, date = date).into_owned()
            } else {
                rust_i18n::t!("alerts.eb_expiry", bank = bank, date = date, days = days)
                    .into_owned()
            }
        }
    }
}

/// "Ouvrir": the page of the alert's target, or the download page of a new version.
fn open_target(target: AlertTarget, cx: &mut App) {
    let route = match target {
        AlertTarget::Asset(asset_id) => Route::AdminAssetDetail {
            asset_id,
            owner: None,
        },
        AlertTarget::Account(id) => Route::AdminAccountDetail { id },
        AlertTarget::Loan(id) => Route::AdminLoanDetail { id },
        AlertTarget::Categorization => Route::Categorization { prefill: None },
        AlertTarget::Cashflow(_) => Route::Cashflow,
        AlertTarget::Import => Route::Import,
        AlertTarget::Update => {
            cx.open_url(&crate::update_check::release_url(cx));
            return;
        }
        AlertTarget::Prices => {
            crate::pages::settings::open_settings(crate::pages::settings::SettingsTab::Prices, cx);
            return;
        }
    };
    app_state::navigate_to(route, cx);
}

/// Icon and colour of a severity (the icon says it too: colour is never alone).
fn severity_style(severity: Severity, cx: &App) -> (IconName, Hsla) {
    match severity {
        Severity::Error => (IconName::CircleX, cx.theme().danger),
        Severity::Warning => (IconName::TriangleAlert, cx.theme().warning),
        Severity::Info => (IconName::Info, cx.theme().info),
    }
}

pub struct AdminAlertsPage {
    show_dismissed: bool,
    _subscriptions: Vec<Subscription>,
}

impl AdminAlertsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        AdminAlertsPage {
            show_dismissed: false,
            _subscriptions: vec![
                cx.observe_global::<AlertsState>(|_, cx| cx.notify()),
                cx.observe_global::<AppData>(|_, cx| cx.notify()),
            ],
        }
    }
}

fn alert_row(alert: &Alert, index: usize, dismissed: bool, cx: &App) -> Div {
    let (icon, color) = severity_style(alert.severity, cx);
    let target = alert.target;
    let key = alert.key.clone();
    let action = if dismissed {
        Button::new(ElementId::NamedInteger(
            "restore-alert".into(),
            index as u64,
        ))
        .label(tr("alerts.restore"))
        .ghost()
        .xsmall()
        .on_click(move |_, _, cx| alerts_state::restore(&key, cx))
    } else {
        Button::new(ElementId::NamedInteger(
            "dismiss-alert".into(),
            index as u64,
        ))
        .label(tr("alerts.dismiss"))
        .ghost()
        .xsmall()
        .on_click(move |_, _, cx| alerts_state::dismiss(&key, cx))
    };
    let mut row = h_flex()
        .gap_3()
        .items_center()
        .py_1p5()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(Icon::new(icon).small().text_color(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .child(alert_message(alert, cx)),
        )
        .child(
            Button::new(ElementId::NamedInteger(
                if dismissed {
                    "open-dismissed"
                } else {
                    "open-alert"
                }
                .into(),
                index as u64,
            ))
            .label(tr("alerts.open"))
            .small()
            .on_click(move |_, _, cx| open_target(target, cx)),
        )
        .child(action);
    if dismissed {
        row = row.opacity(0.6);
    }
    row
}

impl Render for AdminAlertsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = alerts_state::state(cx);
        let alerts = state.alerts.clone();
        let ignored = state.dismissed.clone();
        let settings = Button::new("alerts-settings")
            .label(tr("alerts.settings"))
            .small()
            .on_click(|_, _, cx| {
                crate::pages::settings::open_settings(
                    crate::pages::settings::SettingsTab::Alerts,
                    cx,
                )
            });
        let mut content = v_flex().gap_4();
        if alerts.is_empty() {
            content = content.child(feedback::empty_state(
                cx,
                IconName::CircleCheck,
                tr("alerts.none"),
                tr("alerts.none_text"),
                None,
            ));
        }
        let mut index = 0;
        for (severity, key) in [
            (Severity::Error, "alerts.errors"),
            (Severity::Warning, "alerts.warnings"),
            (Severity::Info, "alerts.infos"),
        ] {
            let group: Vec<&Alert> = alerts.iter().filter(|a| a.severity == severity).collect();
            if group.is_empty() {
                continue;
            }
            let mut list = v_flex();
            for alert in group.iter() {
                list = list.child(alert_row(alert, index, false, cx));
                index += 1;
            }
            content = content.child(layout::card(
                cx,
                Some(rust_i18n::t!(key, count = group.len()).into_owned().into()),
                list,
            ));
        }
        if !ignored.is_empty() {
            let mut list = v_flex();
            for (i, alert) in ignored.iter().enumerate() {
                list = list.child(alert_row(alert, i, true, cx));
            }
            let page = cx.entity().downgrade();
            content = content.child(layout::collapsible_card(
                cx,
                "alerts-dismissed",
                rust_i18n::t!("alerts.dismissed", count = ignored.len()).into_owned(),
                self.show_dismissed,
                move |_, cx| {
                    let _ = page.update(cx, |this, cx| {
                        this.show_dismissed = !this.show_dismissed;
                        cx.notify();
                    });
                },
                None,
                list,
            ));
        }
        layout::page(cx, tr("nav.admin_alerts"), settings, content)
    }
}
