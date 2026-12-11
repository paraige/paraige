//! User preferences shared by the UI and the persistence layer.
//!
//! Each enum has a stable `code()`, used to store the value as text (see `RUST/03-database.md`).

use std::collections::{BTreeMap, HashMap};

use crate::ids::{AccountId, CategoryId};
use crate::ownership::Holder;

/// UI theme chosen by the user. `System` follows the macOS appearance live (light or dark);
/// the others are colour themes, each light or dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
    /// Warm dark grey, gold and silver.
    Premium,
    /// Deep blue.
    Ocean,
    /// Warm light, bronze.
    Sand,
}

impl ThemePreference {
    pub const ALL: [ThemePreference; 6] = [
        ThemePreference::Light,
        ThemePreference::Dark,
        ThemePreference::System,
        ThemePreference::Premium,
        ThemePreference::Ocean,
        ThemePreference::Sand,
    ];

    /// The quick switch of the sidebar.
    pub const BASIC: [ThemePreference; 3] = [
        ThemePreference::Light,
        ThemePreference::Dark,
        ThemePreference::System,
    ];

    pub fn code(self) -> &'static str {
        match self {
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
            ThemePreference::System => "system",
            ThemePreference::Premium => "premium",
            ThemePreference::Ocean => "ocean",
            ThemePreference::Sand => "sand",
        }
    }

    pub fn from_code(code: &str) -> Option<ThemePreference> {
        ThemePreference::ALL
            .into_iter()
            .find(|theme| theme.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            ThemePreference::Light => "theme.light",
            ThemePreference::Dark => "theme.dark",
            ThemePreference::System => "theme.system",
            ThemePreference::Premium => "theme.premium",
            ThemePreference::Ocean => "theme.ocean",
            ThemePreference::Sand => "theme.sand",
        }
    }
}

/// What the owner filter at the top right of the pages offers besides "Tous".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OwnerFilterShows {
    /// The owners, then the groups.
    #[default]
    Both,
    Owners,
    Groups,
}

impl OwnerFilterShows {
    pub const ALL: [OwnerFilterShows; 3] = [
        OwnerFilterShows::Both,
        OwnerFilterShows::Owners,
        OwnerFilterShows::Groups,
    ];

    pub fn code(self) -> &'static str {
        match self {
            OwnerFilterShows::Both => "both",
            OwnerFilterShows::Owners => "owners",
            OwnerFilterShows::Groups => "groups",
        }
    }

    pub fn from_code(code: &str) -> Option<OwnerFilterShows> {
        OwnerFilterShows::ALL
            .into_iter()
            .find(|shows| shows.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            OwnerFilterShows::Both => "owners.filter_shows_both",
            OwnerFilterShows::Owners => "owners.filter_shows_owners",
            OwnerFilterShows::Groups => "owners.filter_shows_groups",
        }
    }

    pub fn owners(self) -> bool {
        self != OwnerFilterShows::Groups
    }

    pub fn groups(self) -> bool {
        self != OwnerFilterShows::Owners
    }
}

/// UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Locale {
    #[default]
    Fr,
    En,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::Fr, Locale::En];

    pub fn code(self) -> &'static str {
        match self {
            Locale::Fr => "fr",
            Locale::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Locale> {
        Locale::ALL.into_iter().find(|locale| locale.code() == code)
    }

    /// Name of the language, shown in the language switch tooltip.
    pub fn i18n_key(self) -> &'static str {
        match self {
            Locale::Fr => "lang.fr",
            Locale::En => "lang.en",
        }
    }
}

const THEME_KEY: &str = "ui.theme";
const LOCALE_KEY: &str = "ui.locale";
const SIDEBAR_HIDDEN_KEY: &str = "ui.sidebar_hidden";
const SECTIONS_COLLAPSED_KEY: &str = "ui.sections_collapsed";
const HELP_DISMISSED_KEY: &str = "ui.help_dismissed";
const NOT_AVAILABLE_KEY: &str = "home.not_available";
const OWNER_FILTER_SHOWS_KEY: &str = "owners.filter_shows";
const DEFAULT_HOLDER_KEY: &str = "owners.default_filter";
const FETCH_ENABLED_KEY: &str = "fetch.enabled";
const FETCH_INTERVAL_KEY: &str = "fetch.interval_hours";
const IMPORT_DIR_KEY: &str = "import.dir";
const IMPORT_MOVE_AFTER_KEY: &str = "import.move_after";
/// Followed by a format id: "import.last_account.CREDIT_MUTUEL_V1".
const IMPORT_LAST_ACCOUNT_PREFIX: &str = "import.last_account.";
const RECURRING_CATEGORIES_KEY: &str = "recurring.categories";
/// Followed by a kind code: "alerts.enabled.stale_price" = "false".
const ALERTS_ENABLED_PREFIX: &str = "alerts.enabled.";
const ALERTS_STALE_PRICE_KEY: &str = "alerts.stale_price_days";
const ALERTS_STALE_BALANCE_KEY: &str = "alerts.stale_balance_days";
const ALERTS_DISMISSED_KEY: &str = "alerts.dismissed";
const ALERTS_EB_EXPIRY_KEY: &str = "alerts.eb_expiry_days";
const BACKUP_AUTO_KEY: &str = "backup.auto";
const BACKUP_KEEP_KEY: &str = "backup.keep";
const PROJECTION_KEY: &str = "projection";
const MCP_ENABLED_KEY: &str = "mcp.enabled";
const MCP_AGGREGATES_KEY: &str = "mcp.aggregates_only";
const BACKUP_LAST_KEY: &str = "backup.last";
const UPDATE_CHECK_KEY: &str = "update.check";
const REFERENCE_CURRENCY_KEY: &str = "currency.reference";
const EB_ENABLED_KEY: &str = "eb.enabled";
const EB_REDIRECT_URL_KEY: &str = "eb.redirect_url";

/// Where the bank sends the user back after an Enable Banking authorisation (RUST/27): a
/// server Paraige runs on this computer for a few minutes. Declared in the Control Panel.
/// Production applications (what users have): Enable Banking requires HTTPS and accepts
/// localhost; the address shown by the browser is pasted into Paraige (RUST/27 §2 b).
pub const EB_DEFAULT_REDIRECT_URL: &str = "https://localhost:9999/callback";
/// Sandbox applications accept HTTP: Paraige receives the answer by itself.
pub const EB_SANDBOX_REDIRECT_URL: &str = "http://localhost:9999/callback";

/// Choices of the number of automatic backups kept.
pub const BACKUP_KEEP_CHOICES: [u32; 4] = [7, 14, 30, 60];

/// Choices of the interval between two automatic price updates.
pub const FETCH_INTERVALS: [u32; 5] = [1, 2, 4, 8, 24];

/// User settings, persisted as key/value strings in the `setting` table (RUST/03-database.md).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub theme: ThemePreference,
    pub locale: Locale,
    /// Pages hidden from the sidebar, by page code (sorted, no duplicates). Empty = all shown.
    pub sidebar_hidden: Vec<String>,
    /// Collapsible sections of the pages (e.g. "Dépenses par jour" in Flux) start closed.
    /// Default: open.
    pub sections_collapsed: bool,
    /// Help notes the user closed ("Do not show again"), by code (sorted, no duplicates).
    pub help_dismissed: Vec<String>,
    /// Types of the financial wealth not counted as available quickly (Home), by code
    /// (`analytics::financial::key_code`, sorted). Default: none.
    pub not_available: Vec<String>,
    /// What the owner filter offers besides "Tous" (Admin › Owners). Default: both.
    pub owner_filter_shows: OwnerFilterShows,
    /// The owner filter's choice when a page opens: `None` = "Tous" (the default).
    pub default_holder: Option<Holder>,
    /// Prices updated automatically (RUST/17-prix-automatiques.md). Default: yes.
    pub fetch_enabled: bool,
    /// Hours between two automatic updates, one of `FETCH_INTERVALS`. Default: 4.
    pub fetch_interval_hours: u32,
    /// Folder scanned for statements (RUST/21-import.md). `None` = not chosen yet.
    pub import_dir: Option<String>,
    /// Move an imported file into the "importés" sub-folder. Default: no.
    pub import_move_after: bool,
    /// Account used last time with each CSV format (preselected next time).
    pub import_last_account: BTreeMap<String, AccountId>,
    /// Categories shown in "Frais fixes" (RUST/22). `None` = the fixed-charge categories.
    pub recurring_categories: Option<Vec<CategoryId>>,
    /// Alert kinds turned off (codes of `alerts::AlertKind::CODES`). Default: none.
    pub alerts_disabled: Vec<String>,
    /// An automatic price older than this is reported (RUST/24). Default: 7.
    pub alerts_stale_price_days: u32,
    /// A balance older than this is reported. Default: 45.
    pub alerts_stale_balance_days: u32,
    /// An Enable Banking authorisation ending within this many days is reported (RUST/27).
    /// Default: 15.
    pub alerts_eb_expiry_days: u32,
    /// Keys of the dismissed alerts.
    pub alerts_dismissed: Vec<String>,
    /// A backup a day, at start or while the app runs (RUST/25). Default: yes.
    pub backup_auto: bool,
    /// Automatic backups kept, one of `BACKUP_KEEP_CHOICES`. Default: 14.
    pub backup_keep: u32,
    /// When the last automatic backup was made.
    pub backup_last: Option<crate::Timestamp>,
    /// Choices of the Projection page (RUST/26a).
    pub projection: ProjectionPrefs,
    /// An assistant may query Paraige through `paraige-mcp` (RUST/29). Default: no.
    pub mcp_enabled: bool,
    /// The assistant only gets totals: no transaction nor label. Default: no.
    pub mcp_aggregates_only: bool,
    /// Asks GitHub once a day whether a newer version of Paraige is out. Default: yes.
    pub update_check: bool,
    /// Currency of every total (ISO code, upper case). Amounts in another currency are
    /// converted to it. Default: EUR.
    pub reference_currency: String,
    /// Bank synchronisation through Enable Banking (RUST/27). Default: no.
    pub eb_enabled: bool,
    /// Return address of the authorisation, as declared in the Enable Banking application.
    pub eb_redirect_url: String,
}

/// Horizons offered by the Projection page, in years.
pub const PROJECTION_HORIZONS: [u32; 4] = [5, 10, 20, 30];

/// Choices of the Projection page, stored as one JSON value. `None`: measured in the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProjectionPrefs {
    pub horizon_years: u32,
    pub monthly_savings_cents: Option<i64>,
    /// Share of the savings that is invested, in %.
    pub invested_pct: Option<u32>,
    /// Yearly inflation in basis points (200 = 2 %).
    pub inflation_bp: u32,
    /// Net worth to reach.
    pub target_cents: Option<i64>,
}

impl Default for ProjectionPrefs {
    fn default() -> ProjectionPrefs {
        ProjectionPrefs {
            horizon_years: 10,
            monthly_savings_cents: None,
            invested_pct: None,
            inflation_bp: 200,
            target_cents: None,
        }
    }
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            theme: ThemePreference::default(),
            locale: Locale::default(),
            sidebar_hidden: Vec::new(),
            sections_collapsed: false,
            help_dismissed: Vec::new(),
            not_available: Vec::new(),
            owner_filter_shows: OwnerFilterShows::Both,
            default_holder: None,
            fetch_enabled: true,
            fetch_interval_hours: 4,
            import_dir: None,
            import_move_after: false,
            import_last_account: BTreeMap::new(),
            recurring_categories: None,
            alerts_disabled: Vec::new(),
            alerts_stale_price_days: 7,
            alerts_stale_balance_days: 45,
            alerts_eb_expiry_days: 15,
            alerts_dismissed: Vec::new(),
            backup_auto: true,
            backup_keep: 14,
            backup_last: None,
            projection: ProjectionPrefs::default(),
            mcp_enabled: false,
            mcp_aggregates_only: false,
            update_check: true,
            reference_currency: "EUR".to_string(),
            eb_enabled: false,
            eb_redirect_url: EB_DEFAULT_REDIRECT_URL.to_string(),
        }
    }
}

impl Settings {
    /// Reads settings from stored pairs. Unknown keys are ignored; invalid values fall back to
    /// the default (with a warning in the log).
    pub fn from_pairs(pairs: &HashMap<String, String>) -> Settings {
        let defaults = Settings::default();
        Settings {
            theme: read(pairs, THEME_KEY, ThemePreference::from_code, defaults.theme),
            locale: read(pairs, LOCALE_KEY, Locale::from_code, defaults.locale),
            sidebar_hidden: pairs
                .get(SIDEBAR_HIDDEN_KEY)
                .map(|codes| parse_codes(codes))
                .unwrap_or_default(),
            sections_collapsed: read(
                pairs,
                SECTIONS_COLLAPSED_KEY,
                parse_bool,
                defaults.sections_collapsed,
            ),
            help_dismissed: pairs
                .get(HELP_DISMISSED_KEY)
                .map(|codes| parse_codes(codes))
                .unwrap_or_default(),
            not_available: pairs
                .get(NOT_AVAILABLE_KEY)
                .map(|codes| parse_codes(codes))
                .unwrap_or_default(),
            owner_filter_shows: read(
                pairs,
                OWNER_FILTER_SHOWS_KEY,
                OwnerFilterShows::from_code,
                defaults.owner_filter_shows,
            ),
            default_holder: pairs
                .get(DEFAULT_HOLDER_KEY)
                .and_then(|code| Holder::from_code(code)),
            fetch_enabled: read(pairs, FETCH_ENABLED_KEY, parse_bool, defaults.fetch_enabled),
            fetch_interval_hours: read(
                pairs,
                FETCH_INTERVAL_KEY,
                parse_interval,
                defaults.fetch_interval_hours,
            ),
            import_dir: pairs
                .get(IMPORT_DIR_KEY)
                .map(|dir| dir.trim().to_string())
                .filter(|dir| !dir.is_empty()),
            import_move_after: read(
                pairs,
                IMPORT_MOVE_AFTER_KEY,
                parse_bool,
                defaults.import_move_after,
            ),
            import_last_account: pairs
                .iter()
                .filter_map(|(key, value)| {
                    let format_id = key.strip_prefix(IMPORT_LAST_ACCOUNT_PREFIX)?;
                    Some((format_id.to_string(), value.parse().ok()?))
                })
                .collect(),
            alerts_disabled: {
                let mut codes: Vec<String> = pairs
                    .iter()
                    .filter(|(_, value)| value.as_str() == "false")
                    .filter_map(|(key, _)| key.strip_prefix(ALERTS_ENABLED_PREFIX))
                    .map(str::to_string)
                    .collect();
                codes.sort();
                codes
            },
            alerts_stale_price_days: read(
                pairs,
                ALERTS_STALE_PRICE_KEY,
                parse_days,
                defaults.alerts_stale_price_days,
            ),
            alerts_stale_balance_days: read(
                pairs,
                ALERTS_STALE_BALANCE_KEY,
                parse_days,
                defaults.alerts_stale_balance_days,
            ),
            alerts_eb_expiry_days: read(
                pairs,
                ALERTS_EB_EXPIRY_KEY,
                parse_days,
                defaults.alerts_eb_expiry_days,
            ),
            backup_auto: read(pairs, BACKUP_AUTO_KEY, parse_bool, defaults.backup_auto),
            backup_keep: read(
                pairs,
                BACKUP_KEEP_KEY,
                |code| {
                    code.parse()
                        .ok()
                        .filter(|n| BACKUP_KEEP_CHOICES.contains(n))
                },
                defaults.backup_keep,
            ),
            backup_last: pairs
                .get(BACKUP_LAST_KEY)
                .and_then(|text| text.parse().ok()),
            mcp_enabled: read(pairs, MCP_ENABLED_KEY, parse_bool, defaults.mcp_enabled),
            mcp_aggregates_only: read(
                pairs,
                MCP_AGGREGATES_KEY,
                parse_bool,
                defaults.mcp_aggregates_only,
            ),
            update_check: read(pairs, UPDATE_CHECK_KEY, parse_bool, defaults.update_check),
            reference_currency: read(
                pairs,
                REFERENCE_CURRENCY_KEY,
                parse_currency,
                defaults.reference_currency,
            ),
            eb_enabled: read(pairs, EB_ENABLED_KEY, parse_bool, defaults.eb_enabled),
            eb_redirect_url: pairs
                .get(EB_REDIRECT_URL_KEY)
                .map(|url| url.trim().to_string())
                .filter(|url| url.starts_with("http"))
                .unwrap_or(defaults.eb_redirect_url),
            projection: pairs
                .get(PROJECTION_KEY)
                .and_then(|json| serde_json::from_str(json).ok())
                .unwrap_or_default(),
            alerts_dismissed: pairs
                .get(ALERTS_DISMISSED_KEY)
                .and_then(|json| serde_json::from_str(json).ok())
                .unwrap_or_default(),
            recurring_categories: pairs.get(RECURRING_CATEGORIES_KEY).map(|ids| {
                ids.split(',')
                    .filter_map(|id| id.trim().parse().ok())
                    .collect()
            }),
        }
    }

    /// Pairs to store, one per setting.
    pub fn to_pairs(&self) -> Vec<(String, String)> {
        vec![
            (THEME_KEY.to_string(), self.theme.code().to_string()),
            (LOCALE_KEY.to_string(), self.locale.code().to_string()),
            (
                SIDEBAR_HIDDEN_KEY.to_string(),
                self.sidebar_hidden.join(","),
            ),
            (
                HELP_DISMISSED_KEY.to_string(),
                self.help_dismissed.join(","),
            ),
            (NOT_AVAILABLE_KEY.to_string(), self.not_available.join(",")),
            (
                OWNER_FILTER_SHOWS_KEY.to_string(),
                self.owner_filter_shows.code().to_string(),
            ),
            (
                DEFAULT_HOLDER_KEY.to_string(),
                self.default_holder.map(Holder::code).unwrap_or_default(),
            ),
            (
                SECTIONS_COLLAPSED_KEY.to_string(),
                self.sections_collapsed.to_string(),
            ),
            (
                FETCH_ENABLED_KEY.to_string(),
                self.fetch_enabled.to_string(),
            ),
            (
                FETCH_INTERVAL_KEY.to_string(),
                self.fetch_interval_hours.to_string(),
            ),
            (
                IMPORT_DIR_KEY.to_string(),
                self.import_dir.clone().unwrap_or_default(),
            ),
            (
                IMPORT_MOVE_AFTER_KEY.to_string(),
                self.import_move_after.to_string(),
            ),
        ]
        .into_iter()
        .chain([
            (BACKUP_AUTO_KEY.to_string(), self.backup_auto.to_string()),
            (BACKUP_KEEP_KEY.to_string(), self.backup_keep.to_string()),
            (
                BACKUP_LAST_KEY.to_string(),
                self.backup_last.map(|t| t.to_string()).unwrap_or_default(),
            ),
            (
                ALERTS_STALE_PRICE_KEY.to_string(),
                self.alerts_stale_price_days.to_string(),
            ),
            (
                ALERTS_STALE_BALANCE_KEY.to_string(),
                self.alerts_stale_balance_days.to_string(),
            ),
            (
                ALERTS_EB_EXPIRY_KEY.to_string(),
                self.alerts_eb_expiry_days.to_string(),
            ),
            (
                ALERTS_DISMISSED_KEY.to_string(),
                serde_json::to_string(&self.alerts_dismissed).expect("strings serialize"),
            ),
            (
                PROJECTION_KEY.to_string(),
                serde_json::to_string(&self.projection).expect("numbers serialize"),
            ),
            (MCP_ENABLED_KEY.to_string(), self.mcp_enabled.to_string()),
            (
                MCP_AGGREGATES_KEY.to_string(),
                self.mcp_aggregates_only.to_string(),
            ),
            (UPDATE_CHECK_KEY.to_string(), self.update_check.to_string()),
            (
                REFERENCE_CURRENCY_KEY.to_string(),
                self.reference_currency.clone(),
            ),
            (EB_ENABLED_KEY.to_string(), self.eb_enabled.to_string()),
            (
                EB_REDIRECT_URL_KEY.to_string(),
                self.eb_redirect_url.clone(),
            ),
        ])
        // Every kind is written, so that turning one back on is saved too.
        .chain(crate::alerts::AlertKind::CODES.iter().map(|code| {
            (
                format!("{ALERTS_ENABLED_PREFIX}{code}"),
                self.alert_enabled(code).to_string(),
            )
        }))
        .chain(self.recurring_categories.as_ref().map(|ids| {
            let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            (RECURRING_CATEGORIES_KEY.to_string(), ids.join(","))
        }))
        .chain(self.import_last_account.iter().map(|(format_id, account)| {
            (
                format!("{IMPORT_LAST_ACCOUNT_PREFIX}{format_id}"),
                account.to_string(),
            )
        }))
        .collect()
    }

    pub fn alert_enabled(&self, code: &str) -> bool {
        !self.alerts_disabled.iter().any(|disabled| disabled == code)
    }

    pub fn set_alert_enabled(&mut self, code: &str, enabled: bool) {
        self.alerts_disabled.retain(|disabled| disabled != code);
        if !enabled {
            self.alerts_disabled.push(code.to_string());
            self.alerts_disabled.sort();
        }
    }

    /// The types not counted as available quickly (Home › Patrimoine financier).
    pub fn not_available_keys(&self) -> Vec<crate::analytics::valuation::BreakdownKey> {
        self.not_available
            .iter()
            .filter_map(|code| crate::analytics::financial::key_from_code(code))
            .collect()
    }

    /// Counts a type as available quickly, or not.
    pub fn set_available(&mut self, code: &str, available: bool) {
        self.not_available.retain(|candidate| candidate != code);
        if !available {
            self.not_available.push(code.to_string());
            self.not_available.sort();
        }
    }

    pub fn is_help_dismissed(&self, code: &str) -> bool {
        self.help_dismissed
            .iter()
            .any(|dismissed| dismissed == code)
    }

    /// A help note is not shown any more.
    pub fn dismiss_help(&mut self, code: &str) {
        if !self.is_help_dismissed(code) {
            self.help_dismissed.push(code.to_string());
            self.help_dismissed.sort();
        }
    }

    pub fn is_hidden_in_sidebar(&self, page_code: &str) -> bool {
        self.sidebar_hidden.iter().any(|code| code == page_code)
    }

    /// Shows or hides a page in the sidebar.
    pub fn set_hidden_in_sidebar(&mut self, page_code: &str, hidden: bool) {
        self.sidebar_hidden.retain(|code| code != page_code);
        if hidden {
            self.sidebar_hidden.push(page_code.to_string());
            self.sidebar_hidden.sort();
        }
    }
}

/// "7" -> 7, between 1 and 3650 days.
fn parse_days(code: &str) -> Option<u32> {
    code.parse().ok().filter(|days| (1..=3650).contains(days))
}

/// "USD": 3 upper-case ASCII letters.
fn parse_currency(code: &str) -> Option<String> {
    (code.len() == 3 && code.chars().all(|c| c.is_ascii_uppercase())).then(|| code.to_string())
}

/// "true" / "false".
fn parse_bool(code: &str) -> Option<bool> {
    code.parse().ok()
}

/// "4" -> 4, only for the offered intervals.
fn parse_interval(code: &str) -> Option<u32> {
    code.parse()
        .ok()
        .filter(|hours| FETCH_INTERVALS.contains(hours))
}

/// "a,b" -> ["a", "b"] (sorted, blanks and duplicates removed).
fn parse_codes(codes: &str) -> Vec<String> {
    let mut list: Vec<String> = codes
        .split(',')
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(str::to_string)
        .collect();
    list.sort();
    list.dedup();
    list
}

/// Value of `key` decoded by `from_code`; `default` when missing or invalid.
fn read<T>(
    pairs: &HashMap<String, String>,
    key: &str,
    from_code: fn(&str) -> Option<T>,
    default: T,
) -> T {
    let Some(code) = pairs.get(key) else {
        return default;
    };
    match from_code(code) {
        Some(value) => value,
        None => {
            log::warn!("invalid value {code:?} for setting {key}, using the default");
            default
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_codes_round_trip() {
        for theme in ThemePreference::ALL {
            assert_eq!(ThemePreference::from_code(theme.code()), Some(theme));
        }
        assert_eq!(ThemePreference::from_code("sepia"), None);
    }

    #[test]
    fn locale_codes_round_trip() {
        for locale in Locale::ALL {
            assert_eq!(Locale::from_code(locale.code()), Some(locale));
        }
        assert_eq!(Locale::from_code("de"), None);
    }

    #[test]
    fn defaults_are_system_theme_and_french() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(Locale::default(), Locale::Fr);
        assert!(Settings::default().fetch_enabled);
        assert_eq!(Settings::default().fetch_interval_hours, 4);
        assert!(Settings::default().update_check);
    }

    #[test]
    fn settings_round_trip_through_pairs() {
        let mut settings = Settings {
            theme: ThemePreference::Dark,
            locale: Locale::En,
            sidebar_hidden: Vec::new(),
            sections_collapsed: true,
            help_dismissed: Vec::new(),
            not_available: Vec::new(),
            owner_filter_shows: OwnerFilterShows::Groups,
            default_holder: Some(Holder::Group(2)),
            fetch_enabled: false,
            fetch_interval_hours: 8,
            import_dir: Some("/Users/me/Relevés".into()),
            import_move_after: true,
            import_last_account: BTreeMap::from([("CCF_V1".to_string(), 7)]),
            recurring_categories: Some(vec![3, 12]),
            alerts_disabled: vec!["stale_balance".into()],
            alerts_stale_price_days: 10,
            alerts_stale_balance_days: 60,
            alerts_eb_expiry_days: 10,
            alerts_dismissed: vec!["budget_exceeded:7:2025-03".into()],
            backup_auto: false,
            backup_keep: 30,
            backup_last: Some("2026-12-02T08:00:00Z".parse().unwrap()),
            projection: ProjectionPrefs {
                horizon_years: 20,
                monthly_savings_cents: Some(80_000),
                invested_pct: Some(60),
                inflation_bp: 250,
                target_cents: None,
            },
            mcp_enabled: true,
            mcp_aggregates_only: true,
            update_check: false,
            reference_currency: "CHF".to_string(),
            eb_enabled: true,
            eb_redirect_url: "http://localhost:9999/api/enablebanking/callback".to_string(),
        };
        settings.set_hidden_in_sidebar("recap", true);
        settings.set_hidden_in_sidebar("holidays", true);
        settings.set_hidden_in_sidebar("recap", true);
        assert_eq!(settings.sidebar_hidden, ["holidays", "recap"]);
        settings.set_hidden_in_sidebar("holidays", false);
        assert!(!settings.is_hidden_in_sidebar("holidays"));
        assert!(settings.is_hidden_in_sidebar("recap"));
        settings.dismiss_help("deferred_card");
        settings.dismiss_help("deferred_card");
        assert_eq!(settings.help_dismissed, ["deferred_card"]);
        settings.set_available("asset:SILVER", false);
        settings.set_available("asset:GOLD", false);
        settings.set_available("asset:SILVER", true);
        assert_eq!(settings.not_available, ["asset:GOLD"]);
        assert_eq!(
            settings.not_available_keys(),
            [crate::analytics::valuation::BreakdownKey::Asset(
                crate::model::AssetType::Gold
            )]
        );
        let pairs: HashMap<String, String> = settings.to_pairs().into_iter().collect();
        assert_eq!(Settings::from_pairs(&pairs), settings);
    }

    #[test]
    fn invalid_or_missing_settings_fall_back_to_defaults() {
        let pairs = HashMap::from([
            ("ui.theme".to_string(), "sepia".to_string()),
            ("unknown.key".to_string(), "x".to_string()),
            ("fetch.interval_hours".to_string(), "5".to_string()),
            ("currency.reference".to_string(), "usd".to_string()),
        ]);
        assert_eq!(Settings::from_pairs(&pairs), Settings::default());
        assert_eq!(Settings::from_pairs(&HashMap::new()), Settings::default());
    }
}
