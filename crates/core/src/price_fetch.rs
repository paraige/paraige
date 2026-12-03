//! Which prices an automatic update fetches, and which fetched prices it saves
//! (RUST/17-prix-automatiques.md). Pure functions: the network calls are in `paraige-fetch`.

use std::fmt;

use crate::analytics::valuation;
use crate::assets_admin;
use crate::ids::AssetId;
use crate::model::{AssetType, PricePoint, PriceSource};
use crate::snapshot::Snapshot;
use crate::{Date, Decimal};

/// What to fetch for one asset.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchJob {
    pub asset_id: AssetId,
    pub source: PriceSource,
    /// Code of the asset for the source (e.g. "MC.PA", "bitcoin", an ISIN).
    pub code: String,
    /// Name of the asset (given to scripts and programs).
    pub label: String,
    pub asset_type: AssetType,
    /// Gold, silver: grams of fine metal per unit.
    pub fine_weight_g: Option<Decimal>,
    /// First day wanted (the day of the last known price, to refresh it).
    pub from: Date,
    /// Today.
    pub to: Date,
}

/// API keys of the price providers, typed by the user. Never logged: `Debug` hides them.
#[derive(Clone, Default, PartialEq)]
pub struct ApiKeys {
    pub eodhd: Option<String>,
    pub coingecko: Option<String>,
}

impl fmt::Debug for ApiKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiKeys")
            .field("eodhd", &self.eodhd.as_ref().map(|_| "***"))
            .field("coingecko", &self.coingecko.as_ref().map(|_| "***"))
            .finish()
    }
}

/// An external price program (RUST/17b-scripts-cours.md), declared in `local.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandSpec {
    /// Program to run, e.g. "/usr/local/bin/ruby". Run directly, without a shell.
    pub program: String,
    pub args: Vec<String>,
    /// Killed after this many seconds.
    pub timeout_s: u64,
}

/// Default `CommandSpec::timeout_s`.
pub const DEFAULT_COMMAND_TIMEOUT_S: u64 = 60;

/// "••••a1b2": the last 4 characters of a key, to show which one is saved.
pub fn masked_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    format!("••••{tail}")
}

/// Source written in `PricePoint::source` for a fetched price, e.g. "fetch:justetf".
pub fn price_source_label(source: &PriceSource) -> String {
    format!("fetch:{}", source.code())
}

/// Assets to update, with the days to fetch.
///
/// - Only automatic sources (scripts and programs included), and assets held on `today` (by at least one owner).
/// - An automatic run (`only` = None) skips the assets already updated successfully today.
/// - `only`: that asset alone, even if not held or already up to date.
/// - `from` = date of the last price (included, to refresh it), else of the first trade, else
///   today.
pub fn fetch_jobs(s: &Snapshot, today: Date, only: Option<AssetId>) -> Vec<FetchJob> {
    s.assets
        .iter()
        .filter(|asset| only.is_none_or(|id| id == asset.id))
        .filter(|asset| asset.price_source.is_automatic())
        .filter(|asset| {
            only.is_some()
                || (valuation::quantity_at(s, None, asset.id, today) > Decimal::ZERO
                    && !updated_today(s, asset.id, today))
        })
        .map(|asset| {
            let last_price = s.prices_of(asset.id).last().map(|price| price.date);
            let first_trade = s.trades_of(asset.id).first().map(|trade| trade.date);
            let from = last_price.or(first_trade).unwrap_or(today).min(today);
            FetchJob {
                asset_id: asset.id,
                source: asset.price_source.clone(),
                code: asset.code_for_source().trim().to_string(),
                label: asset.label.clone(),
                asset_type: asset.asset_type,
                fine_weight_g: assets_admin::fine_weight_g(asset),
                from,
                to: today,
            }
        })
        .collect()
}

/// The last successful update of the asset happened on `today` (local time).
fn updated_today(s: &Snapshot, asset_id: AssetId, today: Date) -> bool {
    s.fetch_status(asset_id)
        .and_then(|status| status.last_ok_at)
        .is_some_and(|last_ok| {
            last_ok
                .to_zoned_datetime(jiff::tz::TimeZone::system())
                .date()
                == today
        })
}

/// Fetched prices to save: EUR, one per day, never over a manual price.
pub fn prices_to_save(
    s: &Snapshot,
    asset_id: AssetId,
    source: &PriceSource,
    quotes: &[(Date, Decimal)],
) -> Vec<PricePoint> {
    let existing = s.prices_of(asset_id);
    quotes
        .iter()
        .filter(|(_, price)| *price > Decimal::ZERO)
        .filter(|(date, _)| {
            !existing
                .iter()
                .any(|price| price.date == *date && price.source == "manual")
        })
        .map(|(date, price)| PricePoint {
            asset_id,
            date: *date,
            currency: "EUR".to_string(),
            price: *price,
            source: price_source_label(source),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;
    use crate::Timestamp;
    use crate::model::{FetchStatus, TradeSide};
    use crate::test_support::SnapshotBuilder;

    fn dec(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn noon(day: Date) -> Timestamp {
        day.at(12, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .unwrap()
            .timestamp()
    }

    #[test]
    fn jobs_for_held_assets_with_an_automatic_source() {
        let today = date(2026, 12, 2);
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "World")
            .trade(1, 1, date(2026, 1, 5), TradeSide::Buy, "2", "100")
            .price(1, date(2026, 11, 18), "110")
            .asset(2, AssetType::Crypto, "BTC")
            .trade(1, 2, date(2026, 3, 1), TradeSide::Buy, "1", "50000")
            .asset(3, AssetType::Watch, "Montre")
            .trade(1, 3, date(2026, 3, 1), TradeSide::Buy, "1", "5000")
            .asset(4, AssetType::Etf, "Vendu")
            .trade(1, 4, date(2026, 1, 5), TradeSide::Buy, "1", "100")
            .trade(1, 4, date(2026, 2, 5), TradeSide::Sell, "1", "110")
            .build();

        let jobs = fetch_jobs(&s, today, None);
        let ids: Vec<AssetId> = jobs.iter().map(|job| job.asset_id).collect();
        // Watch: manual. Asset 4: sold.
        assert_eq!(ids, vec![2, 1]);
        let etf = jobs.iter().find(|job| job.asset_id == 1).unwrap();
        assert_eq!(etf.from, date(2026, 11, 18));
        assert_eq!(etf.to, today);
        assert_eq!(etf.code, "ASSET1");
        let btc = jobs.iter().find(|job| job.asset_id == 2).unwrap();
        assert_eq!(btc.from, date(2026, 3, 1));

        // A sold asset is fetched when asked for.
        let only = fetch_jobs(&s, today, Some(4));
        assert_eq!(only.len(), 1);
        // A manual one never.
        assert!(fetch_jobs(&s, today, Some(3)).is_empty());
    }

    #[test]
    fn an_asset_updated_today_is_skipped_by_automatic_runs() {
        let today = date(2026, 12, 2);
        let status = |day: Date| FetchStatus {
            asset_id: 1,
            last_attempt_at: noon(day),
            last_ok_at: Some(noon(day)),
            last_error: None,
        };
        let build = |day: Date| {
            SnapshotBuilder::new()
                .owner(1, "Alex")
                .asset(1, AssetType::Etf, "World")
                .trade(1, 1, date(2026, 1, 5), TradeSide::Buy, "2", "100")
                .fetch_status(status(day))
                .build()
        };
        assert!(fetch_jobs(&build(today), today, None).is_empty());
        assert_eq!(fetch_jobs(&build(today), today, Some(1)).len(), 1);
        let yesterday = date(2026, 12, 1);
        assert_eq!(fetch_jobs(&build(yesterday), today, None).len(), 1);
    }

    #[test]
    fn manual_prices_are_never_overwritten() {
        let s = SnapshotBuilder::new()
            .asset(1, AssetType::Etf, "World")
            .price(1, date(2026, 11, 30), "100")
            .build();
        let quotes = [
            (date(2026, 11, 30), dec("101")),
            (date(2026, 12, 1), dec("102")),
            (date(2026, 12, 2), dec("0")),
        ];
        let saved = prices_to_save(&s, 1, &PriceSource::JustEtf, &quotes);
        // `price()` of the builder is a manual price.
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].date, date(2026, 12, 1));
        assert_eq!(saved[0].source, "fetch:justetf");
        assert_eq!(saved[0].currency, "EUR");
    }

    #[test]
    fn keys_are_masked() {
        assert_eq!(masked_key("abcdef123456"), "••••3456");
        assert_eq!(masked_key("ab"), "••••ab");
        let keys = ApiKeys {
            eodhd: Some("secret".to_string()),
            coingecko: None,
        };
        assert!(!format!("{keys:?}").contains("secret"));
    }
}
