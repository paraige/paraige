//! Alerts (RUST/24-alertes.md): what needs an action. One small function per kind, over the
//! snapshot; `evaluate` gathers them, without the disabled kinds and the dismissed alerts.

use crate::analytics::cashflow::cashflow_month;
use crate::analytics::valuation::{latest_balance_at, quantity_at};
use crate::dates::add_days;

use crate::ids::{AccountId, AssetId, BankId, CategoryId, LoanId};
use crate::model::AccountType;
use crate::settings::Settings;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money, YearMonth};

/// Uncategorized transactions are looked for over this many days.
pub const UNCATEGORIZED_DAYS: i64 = 90;

/// What an alert says. The interface writes the message from these values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertKind {
    /// A held asset has no price (in any currency) dated this year.
    MissingPriceThisYear { asset_id: AssetId, year: i16 },
    /// A held asset with an automatic source has an old last price.
    StalePrice {
        asset_id: AssetId,
        last: Date,
        days: i64,
    },
    /// The last automatic price update of the asset failed.
    FetchError { asset_id: AssetId, message: String },
    /// An open checking, savings or card account has an old balance (or none).
    StaleBalance {
        account_id: AccountId,
        last: Option<Date>,
    },
    /// Transactions without category over the last 90 days.
    UncategorizedTx { count: usize },
    /// The current month's spending of a category is over its budget.
    BudgetExceeded {
        category_id: CategoryId,
        month: YearMonth,
        actual: Money,
        budget: Money,
    },
    /// CSV files of the import folder not imported yet.
    NewFilesToImport { count: usize },
    /// A newer version of Paraige is published.
    UpdateAvailable { version: String },
    /// Amounts in `currency` are needed from `since` on, but no exchange rate is known that
    /// early (never fetched, or a currency the ECB does not publish): they count for zero.
    MissingFxRate { currency: String, since: Date },
    /// The Enable Banking authorisation of a bank ends within the threshold, or has ended
    /// (`days` <= 0). `account_id`: a linked account of the bank, whose page renews it.
    BankAuthExpiring {
        bank_id: BankId,
        account_id: AccountId,
        until: Date,
        days: i64,
    },
}

impl AlertKind {
    /// Every kind's code (setting "alerts.enabled.<code>").
    pub const CODES: [&'static str; 10] = [
        "missing_price",
        "stale_price",
        "fetch_error",
        "stale_balance",
        "uncategorized",
        "budget_exceeded",
        "files_to_import",
        "update_available",
        "missing_fx_rate",
        "eb_expiry",
    ];

    pub fn code(&self) -> &'static str {
        match self {
            AlertKind::MissingPriceThisYear { .. } => "missing_price",
            AlertKind::StalePrice { .. } => "stale_price",
            AlertKind::FetchError { .. } => "fetch_error",
            AlertKind::StaleBalance { .. } => "stale_balance",
            AlertKind::UncategorizedTx { .. } => "uncategorized",
            AlertKind::BudgetExceeded { .. } => "budget_exceeded",
            AlertKind::NewFilesToImport { .. } => "files_to_import",
            AlertKind::UpdateAvailable { .. } => "update_available",
            AlertKind::MissingFxRate { .. } => "missing_fx_rate",
            AlertKind::BankAuthExpiring { .. } => "eb_expiry",
        }
    }

    pub fn severity(&self) -> Severity {
        match self {
            AlertKind::FetchError { .. } => Severity::Error,
            AlertKind::BankAuthExpiring { days, .. } if *days <= 0 => Severity::Error,
            AlertKind::BankAuthExpiring { .. } => Severity::Warning,
            AlertKind::MissingPriceThisYear { .. }
            | AlertKind::StalePrice { .. }
            | AlertKind::BudgetExceeded { .. }
            | AlertKind::MissingFxRate { .. } => Severity::Warning,
            AlertKind::StaleBalance { .. }
            | AlertKind::UncategorizedTx { .. }
            | AlertKind::NewFilesToImport { .. }
            | AlertKind::UpdateAvailable { .. } => Severity::Info,
        }
    }

    /// Where "Ouvrir" leads.
    pub fn target(&self) -> AlertTarget {
        match self {
            AlertKind::MissingPriceThisYear { asset_id, .. }
            | AlertKind::StalePrice { asset_id, .. }
            | AlertKind::FetchError { asset_id, .. } => AlertTarget::Asset(*asset_id),
            AlertKind::StaleBalance { account_id, .. } => AlertTarget::Account(*account_id),
            AlertKind::UncategorizedTx { .. } => AlertTarget::Categorization,
            AlertKind::BudgetExceeded { month, .. } => AlertTarget::Cashflow(*month),
            AlertKind::NewFilesToImport { .. } => AlertTarget::Import,
            AlertKind::UpdateAvailable { .. } => AlertTarget::Update,
            AlertKind::MissingFxRate { .. } => AlertTarget::Prices,
            AlertKind::BankAuthExpiring { account_id, .. } => AlertTarget::Account(*account_id),
        }
    }

    /// Stable key, to dismiss the alert: "stale_price:12", "budget_exceeded:7:2025-03"…
    /// A budget alert holds its month: dismissing it in March does not dismiss April.
    pub fn key(&self) -> String {
        match self {
            AlertKind::MissingPriceThisYear { asset_id, year } => {
                format!("missing_price:{asset_id}:{year}")
            }
            AlertKind::StalePrice { asset_id, .. } => format!("stale_price:{asset_id}"),
            AlertKind::FetchError { asset_id, .. } => format!("fetch_error:{asset_id}"),
            AlertKind::StaleBalance { account_id, .. } => format!("stale_balance:{account_id}"),
            AlertKind::UncategorizedTx { .. } => "uncategorized".to_string(),
            AlertKind::BudgetExceeded {
                category_id, month, ..
            } => format!("budget_exceeded:{category_id}:{month}"),
            AlertKind::NewFilesToImport { .. } => "files_to_import".to_string(),
            // Dismissing 0.2.0 does not dismiss 0.3.0.
            AlertKind::UpdateAvailable { version } => format!("update_available:{version}"),
            AlertKind::MissingFxRate { currency, .. } => format!("missing_fx_rate:{currency}"),
            // Dismissing one authorisation does not dismiss the next one.
            AlertKind::BankAuthExpiring { bank_id, until, .. } => {
                format!("eb_expiry:{bank_id}:{until}")
            }
        }
    }
}

/// Sorted most serious first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertTarget {
    Asset(AssetId),
    Account(AccountId),
    Loan(LoanId),
    Categorization,
    Cashflow(YearMonth),
    Import,
    /// Where to download the new version.
    Update,
    /// Settings › Prices (automatic updates, which fetch the exchange rates too).
    Prices,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub key: String,
    pub kind: AlertKind,
    pub severity: Severity,
    pub target: AlertTarget,
}

impl Alert {
    fn new(kind: AlertKind) -> Alert {
        Alert {
            key: kind.key(),
            severity: kind.severity(),
            target: kind.target(),
            kind,
        }
    }
}

pub struct AlertContext<'a> {
    pub today: Date,
    /// Thresholds, enabled kinds, dismissed keys.
    pub settings: &'a Settings,
    /// Result of the last scan of the import folder.
    pub files_to_import: usize,
    /// Latest published version ("0.2.0"), when it was checked. None: unknown or check off.
    pub latest_version: Option<&'a str>,
}

fn is_held(s: &Snapshot, asset_id: AssetId, today: Date) -> bool {
    quantity_at(s, None, asset_id, today) != Decimal::ZERO
}

fn days_between(from: Date, to: Date) -> i64 {
    (to - from).get_days() as i64
}

fn missing_price_this_year(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let year = ctx.today.year();
    s.assets
        .iter()
        .filter(|asset| is_held(s, asset.id, ctx.today))
        .filter(|asset| {
            !s.quotes_of(asset.id)
                .iter()
                .any(|price| price.date.year() == year)
        })
        .map(|asset| {
            Alert::new(AlertKind::MissingPriceThisYear {
                asset_id: asset.id,
                year,
            })
        })
        .collect()
}

fn stale_price(s: &Snapshot, ctx: &AlertContext, missing: &[Alert]) -> Vec<Alert> {
    let max_days = i64::from(ctx.settings.alerts_stale_price_days);
    s.assets
        .iter()
        .filter(|asset| asset.price_source.is_automatic() && is_held(s, asset.id, ctx.today))
        // Already reported as having no price this year.
        .filter(|asset| {
            !missing.iter().any(|alert| {
                matches!(alert.kind, AlertKind::MissingPriceThisYear { asset_id, .. } if asset_id == asset.id)
            })
        })
        .filter_map(|asset| {
            let last = s.quotes_of(asset.id).last()?.date;
            let days = days_between(last, ctx.today);
            (days > max_days).then(|| {
                Alert::new(AlertKind::StalePrice {
                    asset_id: asset.id,
                    last,
                    days,
                })
            })
        })
        .collect()
}

fn fetch_error(s: &Snapshot) -> Vec<Alert> {
    s.fetch_statuses()
        .filter(|status| {
            s.asset(status.asset_id)
                .is_some_and(|asset| asset.price_source.is_automatic())
        })
        .filter_map(|status| {
            let message = status.last_error.clone()?;
            Some(Alert::new(AlertKind::FetchError {
                asset_id: status.asset_id,
                message,
            }))
        })
        .collect()
}

fn stale_balance(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let max_days = i64::from(ctx.settings.alerts_stale_balance_days);
    s.accounts
        .iter()
        .filter(|account| account.is_open_at(ctx.today))
        .filter(|account| {
            matches!(
                account.account_type,
                AccountType::Checking | AccountType::Savings | AccountType::Card
            )
        })
        // An account holding assets is worth their value: no balance to wait for (RUST/33).
        .filter(|account| !s.holds_assets(account.id))
        .filter_map(|account| {
            let last = latest_balance_at(s, account.id, ctx.today).map(|point| point.date);
            let stale = last.is_none_or(|date| days_between(date, ctx.today) > max_days);
            stale.then(|| {
                Alert::new(AlertKind::StaleBalance {
                    account_id: account.id,
                    last,
                })
            })
        })
        .collect()
}

fn uncategorized(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let from = add_days(ctx.today, -(UNCATEGORIZED_DAYS - 1));
    let to = add_days(ctx.today, 1);
    let count = s
        .txs
        .range(from, to)
        .iter()
        .filter(|tx| tx.category_id.is_none())
        .count();
    if count == 0 {
        return Vec::new();
    }
    vec![Alert::new(AlertKind::UncategorizedTx { count })]
}

fn budget_exceeded(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let month = YearMonth::of(ctx.today);
    cashflow_month(s, month, None)
        .budget_lines
        .into_iter()
        .filter(|line| line.budget.is_positive() && line.actual > line.budget)
        .map(|line| {
            Alert::new(AlertKind::BudgetExceeded {
                category_id: line.category_id,
                month,
                actual: line.actual,
                budget: line.budget,
            })
        })
        .collect()
}

fn files_to_import(ctx: &AlertContext) -> Vec<Alert> {
    if ctx.files_to_import == 0 {
        return Vec::new();
    }
    vec![Alert::new(AlertKind::NewFilesToImport {
        count: ctx.files_to_import,
    })]
}

/// Currencies needed before their first known rate (or without any rate).
fn missing_fx_rate(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    crate::fx::currencies_needed(s, ctx.today)
        .into_iter()
        .filter(|(currency, since)| {
            s.fx_rates_of(currency)
                .first()
                .is_none_or(|(first, _)| first > since)
        })
        .map(|(currency, since)| Alert::new(AlertKind::MissingFxRate { currency, since }))
        .collect()
}

/// Enable Banking authorisations ending within the threshold (or ended), of the banks that
/// still have a linked account.
fn bank_auth_expiring(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let max_days = i64::from(ctx.settings.alerts_eb_expiry_days);
    s.eb_banks
        .iter()
        .filter(|bank| bank.session_id.is_some())
        .filter_map(|bank| {
            let until = bank
                .valid_until?
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .date();
            let account_id = s
                .eb_links
                .iter()
                .map(|link| link.account_id)
                .find(|id| s.account(*id).and_then(|a| a.bank_id) == Some(bank.bank_id))?;
            let days = days_between(ctx.today, until);
            (days <= max_days).then(|| {
                Alert::new(AlertKind::BankAuthExpiring {
                    bank_id: bank.bank_id,
                    account_id,
                    until,
                    days,
                })
            })
        })
        .collect()
}

fn update_available(ctx: &AlertContext) -> Vec<Alert> {
    match ctx.latest_version {
        Some(latest) if crate::version::is_newer(latest, crate::version::CURRENT) => {
            vec![Alert::new(AlertKind::UpdateAvailable {
                version: latest.trim_start_matches('v').to_string(),
            })]
        }
        _ => Vec::new(),
    }
}

/// Every alert of the enabled kinds (dismissed ones included), sorted.
fn all(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let missing = missing_price_this_year(s, ctx);
    let mut alerts = stale_price(s, ctx, &missing);
    alerts.extend(missing);
    alerts.extend(fetch_error(s));
    alerts.extend(stale_balance(s, ctx));
    alerts.extend(uncategorized(s, ctx));
    alerts.extend(budget_exceeded(s, ctx));
    alerts.extend(files_to_import(ctx));
    alerts.extend(update_available(ctx));
    alerts.extend(missing_fx_rate(s, ctx));
    alerts.extend(bank_auth_expiring(s, ctx));
    alerts.retain(|alert| ctx.settings.alert_enabled(alert.kind.code()));
    alerts.sort_by(|a, b| {
        (a.severity, a.kind.code(), &a.key).cmp(&(b.severity, b.kind.code(), &b.key))
    });
    alerts
}

/// Active alerts: enabled kinds, not dismissed. Most serious first.
pub fn evaluate(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let mut alerts = all(s, ctx);
    alerts.retain(|alert| !ctx.settings.alerts_dismissed.contains(&alert.key));
    alerts
}

/// The dismissed ones that still apply (section "Ignorées").
pub fn dismissed(s: &Snapshot, ctx: &AlertContext) -> Vec<Alert> {
    let mut alerts = all(s, ctx);
    alerts.retain(|alert| ctx.settings.alerts_dismissed.contains(&alert.key));
    alerts
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AssetType, FetchStatus, PriceSource, TradeSide};
    use crate::test_support::SnapshotBuilder;
    use crate::{Timestamp, YearMonth};

    const TODAY: Date = date(2025, 6, 15);

    fn kinds(s: &Snapshot, settings: &Settings, files: usize) -> Vec<String> {
        let ctx = AlertContext {
            today: TODAY,
            settings,
            files_to_import: files,
            latest_version: None,
        };
        evaluate(s, &ctx)
            .iter()
            .map(|alert| alert.key.clone())
            .collect()
    }

    fn quiet() -> Settings {
        Settings::default()
    }

    #[test]
    fn enable_banking_authorisations_ending_soon() {
        let at = |d: Date| {
            d.at(12, 0, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .unwrap()
                .timestamp()
        };
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .bank(1, "Banque 1")
            .bank(2, "Banque 2")
            .bank(3, "Banque 3")
            .bank(4, "Banque 4")
            .account(1, 1, AccountType::Checking)
            .account_bank(1, 1)
            .account(2, 1, AccountType::Checking)
            .account_bank(2, 2)
            .account(3, 1, AccountType::Checking)
            .account_bank(3, 3)
            .account(4, 1, AccountType::Checking)
            .account_bank(4, 4)
            .balance(1, TODAY, 100)
            .balance(2, TODAY, 100)
            .balance(3, TODAY, 100)
            .balance(4, TODAY, 100)
            // Ends in 10 days, in 40 days, ended 2 days ago; bank 4: no linked account.
            .eb_bank(1, at(add_days(TODAY, 10)))
            .eb_bank(2, at(add_days(TODAY, 40)))
            .eb_bank(3, at(add_days(TODAY, -2)))
            .eb_bank(4, at(add_days(TODAY, 1)))
            .eb_link(1)
            .eb_link(2)
            .eb_link(3)
            .build();
        let settings = quiet();
        let ctx = AlertContext {
            today: TODAY,
            settings: &settings,
            files_to_import: 0,
            latest_version: None,
        };
        let alerts: Vec<Alert> = evaluate(&s, &ctx)
            .into_iter()
            .filter(|alert| alert.kind.code() == "eb_expiry")
            .collect();
        let keys: Vec<&str> = alerts.iter().map(|alert| alert.key.as_str()).collect();
        assert_eq!(keys, ["eb_expiry:3:2025-06-13", "eb_expiry:1:2025-06-25"]);
        assert_eq!(alerts[0].severity, Severity::Error);
        assert_eq!(alerts[1].target, AlertTarget::Account(1));
        let mut settings = quiet();
        settings.alerts_eb_expiry_days = 45;
        let ctx = AlertContext {
            settings: &settings,
            ..ctx
        };
        assert_eq!(
            evaluate(&s, &ctx)
                .iter()
                .filter(|alert| alert.kind.code() == "eb_expiry")
                .count(),
            3
        );
    }

    #[test]
    fn missing_exchange_rates_are_reported_once_per_currency() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Savings)
            .account_currency(1, "USD")
            .balance(1, date(2025, 1, 2), 100_000)
            .account(2, 1, AccountType::Savings)
            .account_currency(2, "GBP")
            .balance(2, date(2025, 3, 3), 100_000)
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2025, 2, 1), 12)
            .loan_currency(1, "GBP")
            // Dollars from their first day on; pounds only from April.
            .fx_rate("USD", date(2025, 1, 2), "0.9")
            .fx_rate("GBP", date(2025, 4, 1), "1.2")
            .build();
        let mut settings = quiet();
        settings.set_alert_enabled("stale_balance", false);
        let ctx = AlertContext {
            today: TODAY,
            settings: &settings,
            files_to_import: 0,
            latest_version: None,
        };
        let alerts = evaluate(&s, &ctx);
        assert_eq!(alerts.len(), 1);
        assert_eq!(
            alerts[0].kind,
            AlertKind::MissingFxRate {
                currency: "GBP".into(),
                since: date(2025, 2, 1)
            }
        );
        assert_eq!(alerts[0].target, AlertTarget::Prices);
    }

    #[test]
    fn a_price_in_another_currency_counts_as_a_price() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "S&P 500")
            .trade(1, 1, date(2024, 1, 2), TradeSide::Buy, "1", "100")
            .price_in(1, date(2025, 6, 2), "120", "USD")
            .fx_rate("USD", date(2024, 1, 2), "0.9")
            .build();
        let mut settings = quiet();
        settings.set_alert_enabled("stale_price", false);
        assert_eq!(kinds(&s, &settings, 0), Vec::<String>::new());
    }

    #[test]
    fn missing_price_only_for_held_assets() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "Held")
            .asset(2, AssetType::Etf, "Sold")
            .asset(3, AssetType::Etf, "Priced")
            .trade(1, 1, date(2024, 1, 2), TradeSide::Buy, "10", "50")
            .trade(1, 2, date(2024, 1, 2), TradeSide::Buy, "10", "50")
            .trade(1, 2, date(2024, 6, 2), TradeSide::Sell, "10", "60")
            .trade(1, 3, date(2024, 1, 2), TradeSide::Buy, "1", "50")
            .price(1, date(2024, 12, 31), "55")
            .price(3, date(2025, 3, 1), "55")
            .asset_source(1, PriceSource::Manual)
            .asset_source(3, PriceSource::Manual)
            .build();
        assert_eq!(kinds(&s, &quiet(), 0), ["missing_price:1:2025"]);
    }

    #[test]
    fn stale_price_after_the_threshold_without_duplicate() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Crypto, "Fresh")
            .asset(2, AssetType::Crypto, "Old")
            .asset(3, AssetType::Crypto, "Never this year")
            .asset_source(1, PriceSource::CoinGecko)
            .asset_source(2, PriceSource::CoinGecko)
            .asset_source(3, PriceSource::CoinGecko)
            .trade(1, 1, date(2024, 1, 2), TradeSide::Buy, "1", "50")
            .trade(1, 2, date(2024, 1, 2), TradeSide::Buy, "1", "50")
            .trade(1, 3, date(2024, 1, 2), TradeSide::Buy, "1", "50")
            .price(1, date(2025, 6, 8), "1") // 7 days: not stale
            .price(2, date(2025, 6, 7), "1") // 8 days: stale
            .price(3, date(2024, 12, 1), "1")
            .build();
        assert_eq!(
            kinds(&s, &quiet(), 0),
            ["missing_price:3:2025", "stale_price:2"]
        );
    }

    #[test]
    fn fetch_error_from_the_statuses() {
        let s = SnapshotBuilder::new()
            .asset(1, AssetType::Crypto, "BTC")
            .asset_source(1, PriceSource::CoinGecko)
            .fetch_status(FetchStatus {
                asset_id: 1,
                last_attempt_at: Timestamp::UNIX_EPOCH,
                last_ok_at: None,
                last_error: Some("not found".into()),
            })
            .build();
        let ctx = AlertContext {
            today: TODAY,
            settings: &quiet(),
            files_to_import: 0,
            latest_version: None,
        };
        let alerts = evaluate(&s, &ctx);
        assert_eq!(alerts[0].severity, Severity::Error);
        assert_eq!(
            alerts[0].kind,
            AlertKind::FetchError {
                asset_id: 1,
                message: "not found".into()
            }
        );
    }

    #[test]
    fn stale_balance() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Checking)
            .account(3, 1, AccountType::Checking)
            .account(4, 1, AccountType::Brokerage)
            .account(5, 1, AccountType::Savings)
            .account_closed(3, date(2025, 1, 1))
            .balance(1, date(2025, 5, 1), 100) // 45 days: fine
            .balance(2, date(2025, 4, 30), 100) // 46 days: stale
            .build();
        assert_eq!(
            kinds(&s, &quiet(), 0),
            ["stale_balance:2", "stale_balance:5"]
        );
    }

    #[test]
    fn uncategorized_over_90_days() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Brokerage)
            .tx(1, date(2025, 3, 17), -100, None) // 91 days ago
            .tx(1, date(2025, 3, 18), -100, None) // 90 days: counted
            .tx(1, date(2025, 6, 15), -100, None)
            .build();
        let ctx = AlertContext {
            today: TODAY,
            settings: &quiet(),
            files_to_import: 0,
            latest_version: None,
        };
        assert_eq!(
            evaluate(&s, &ctx)[0].kind,
            AlertKind::UncategorizedTx { count: 2 }
        );
    }

    #[test]
    fn budget_exceeded_this_month() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Brokerage)
            .category(5, "Restaurant")
            .category(6, "Courses")
            .budget(5, 15_000)
            .budget(6, 50_000)
            .tx(1, date(2025, 6, 3), -20_000, Some(5))
            .tx(1, date(2025, 6, 4), 2_000, Some(5)) // refund: net 180 €
            .tx(1, date(2025, 6, 5), -10_000, Some(6))
            .tx(1, date(2025, 5, 5), -90_000, Some(6)) // last month
            .build();
        let ctx = AlertContext {
            today: TODAY,
            settings: &quiet(),
            files_to_import: 0,
            latest_version: None,
        };
        assert_eq!(
            evaluate(&s, &ctx),
            [Alert::new(AlertKind::BudgetExceeded {
                category_id: 5,
                month: YearMonth::new(2025, 6),
                actual: Money::from_cents(18_000),
                budget: Money::from_cents(15_000),
            })]
        );
        assert_eq!(evaluate(&s, &ctx)[0].key, "budget_exceeded:5:2025-06");
    }

    #[test]
    fn update_available_only_for_a_newer_version() {
        let s = SnapshotBuilder::new().build();
        let settings = quiet();
        let keys = |latest: Option<&str>| -> Vec<String> {
            let ctx = AlertContext {
                today: TODAY,
                settings: &settings,
                files_to_import: 0,
                latest_version: latest,
            };
            evaluate(&s, &ctx)
                .into_iter()
                .map(|alert| alert.key)
                .collect()
        };
        assert_eq!(keys(Some("v99.0.0")), ["update_available:99.0.0"]);
        assert!(keys(Some(crate::version::CURRENT)).is_empty());
        assert!(keys(Some("0.0.1")).is_empty());
        assert!(keys(None).is_empty());
    }

    #[test]
    fn files_disabled_dismissed_and_sorted() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .asset(1, AssetType::Etf, "Held")
            .trade(1, 1, date(2024, 1, 2), TradeSide::Buy, "1", "50")
            .build();
        let mut settings = quiet();
        // Error-free: warning (missing price) before infos (balance, files).
        assert_eq!(
            kinds(&s, &settings, 2),
            ["missing_price:1:2025", "files_to_import", "stale_balance:1"]
        );
        assert_eq!(kinds(&s, &settings, 0).len(), 2);
        settings.set_alert_enabled("stale_balance", false);
        assert_eq!(kinds(&s, &settings, 0), ["missing_price:1:2025"]);
        settings
            .alerts_dismissed
            .push("missing_price:1:2025".into());
        assert_eq!(kinds(&s, &settings, 0), Vec::<String>::new());
        let ctx = AlertContext {
            today: TODAY,
            settings: &settings,
            files_to_import: 0,
            latest_version: None,
        };
        assert_eq!(dismissed(&s, &ctx).len(), 1);
    }
}
