//! HTTP clients: asset price sources (RUST/17-prix-automatiques.md), the check for a newer
//! release, and Enable Banking (RUST/27).
//!
//! Every function here is blocking: call it from a background thread, never from the UI.
//! One module per source, each with a `fetch` function (network) and `parse_*` functions (pure,
//! tested on small synthetic responses).

mod coingecko;
mod command;
pub mod enable_banking;
mod eodhd;
mod frankfurter;
mod http;
mod justetf;
mod metal;
pub mod release;
pub mod script;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use paraige_core::model::PriceSource;
use paraige_core::price_fetch::{ApiKeys, CommandSpec, FetchJob};
use paraige_core::{Date, Decimal};

pub use http::agent;
pub use script::ScriptInfo;

/// What the user added to Paraige, outside the database: Lua scripts and external programs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extensions {
    /// Folder of the user's `.lua` scripts (None: bundled scripts only).
    pub scripts_dir: Option<PathBuf>,
    /// External programs of `local.json`, by name.
    pub commands: BTreeMap<String, CommandSpec>,
}

/// Prices fetched for one asset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fetched {
    /// EUR prices, sorted by date, one per day.
    pub quotes: Vec<(Date, Decimal)>,
    /// Code found by the source, to save on the asset (CoinGecko id found from a symbol).
    pub resolved_code: Option<String>,
}

/// Fetches the prices of `job.from ..= job.to` (or only today's, when the source has no
/// history). Errors are short English messages, without the API key.
pub fn fetch(
    agent: &ureq::Agent,
    job: &FetchJob,
    keys: &ApiKeys,
    extensions: &Extensions,
) -> anyhow::Result<Fetched> {
    let result = match &job.source {
        PriceSource::JustEtf => justetf::fetch(agent, job),
        PriceSource::Eodhd => eodhd::fetch(agent, job, keys.eodhd.as_deref()),
        PriceSource::CoinGecko => coingecko::fetch(agent, job, keys.coingecko.as_deref()),
        PriceSource::MetalSpot => metal::fetch(agent, job),
        PriceSource::Manual => anyhow::bail!("manual price: nothing to fetch"),
        PriceSource::Script(name) => {
            script::fetch(agent, job, name, extensions.scripts_dir.as_deref())
        }
        PriceSource::Command(name) => match extensions.commands.get(name) {
            Some(spec) => command::fetch(job, name, spec),
            None => anyhow::bail!("program {name:?} is not declared on this computer"),
        },
    };
    let mut fetched = result.map_err(|error| http::without_keys(error, keys))?;
    fetched.quotes.retain(|(date, _)| *date <= job.to);
    // 0.13627708166485594 -> 0.136277: enough for a crypto worth a few cents.
    for (_, price) in &mut fetched.quotes {
        *price = price.round_dp(6).normalize();
    }
    if fetched.quotes.is_empty() {
        anyhow::bail!("no price returned: check the code");
    }
    Ok(fetched)
}

/// Exchange rates of `job.currency` (euros per unit, ECB working days), sorted by date, from a
/// few days before `job.from` (a week-end or a holiday has no rate: the previous one is needed)
/// to `job.to`. A currency the ECB does not publish gives a clear error.
pub fn exchange_rates(
    agent: &ureq::Agent,
    job: &paraige_core::fx::FxJob,
) -> anyhow::Result<Vec<paraige_core::model::FxRate>> {
    let rates = frankfurter::rates_to_eur(agent, &job.currency, job.from, job.to).map_err(
        |error| {
            if format!("{error:#}").contains("HTTP 404") {
                anyhow::anyhow!(
                    "no exchange rate for {}: the European Central Bank does not publish this currency",
                    job.currency
                )
            } else {
                error
            }
        },
    )?;
    Ok(rates
        .into_iter()
        .filter(|(date, _)| *date <= job.to)
        .map(|(date, eur_per_unit)| paraige_core::model::FxRate {
            currency: job.currency.clone(),
            date,
            eur_per_unit: eur_per_unit.normalize(),
            source: "ecb".to_string(),
        })
        .collect())
}

/// Time to wait after a request to this source, to respect its rate limits.
pub fn pause_after(source: &PriceSource, keys: &ApiKeys) -> Duration {
    match source {
        // Without a key, CoinGecko allows about 5 requests per minute, shared by IP.
        PriceSource::CoinGecko if keys.coingecko.is_none() => Duration::from_secs(15),
        PriceSource::CoinGecko => Duration::from_secs(2),
        PriceSource::JustEtf | PriceSource::Script(_) => Duration::from_secs(1),
        PriceSource::Command(_) => Duration::ZERO,
        _ => Duration::from_millis(500),
    }
}

/// The quotes from `from` on, and always the latest one: a fund not quoted since `from` still
/// gives its last price (nothing new is not an error). `quotes` is sorted.
fn since(quotes: Vec<(Date, Decimal)>, from: Date) -> Vec<(Date, Decimal)> {
    let latest = quotes.last().copied();
    let mut result: Vec<(Date, Decimal)> = quotes
        .into_iter()
        .filter(|(date, _)| *date >= from)
        .collect();
    if result.is_empty() {
        result.extend(latest);
    }
    result
}

/// One price per day: when a day appears twice, the last value wins. Sorted by date.
fn one_per_day(mut quotes: Vec<(Date, Decimal)>) -> Vec<(Date, Decimal)> {
    quotes.sort_by_key(|(date, _)| *date); // stable: same-day values keep their order
    let mut result: Vec<(Date, Decimal)> = Vec::with_capacity(quotes.len());
    for (date, price) in quotes {
        match result.last_mut() {
            Some(last) if last.0 == date => last.1 = price,
            _ => result.push((date, price)),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    #[ignore = "network: real requests to api.frankfurter.dev"]
    fn real_exchange_rates() {
        let job = |currency: &str| paraige_core::fx::FxJob {
            currency: currency.to_string(),
            from: date(2025, 6, 2),
            to: date(2025, 6, 6),
        };
        let rates = exchange_rates(&agent(), &job("USD")).unwrap();
        assert!(rates.iter().any(|rate| rate.date == date(2025, 6, 6)));
        assert!(rates.iter().all(|rate| rate.currency == "USD"));
        let error = exchange_rates(&agent(), &job("ARS")).unwrap_err();
        assert!(
            format!("{error:#}").contains("does not publish"),
            "{error:#}"
        );
    }

    #[test]
    fn keeps_the_latest_quote_even_when_older() {
        let quotes = vec![
            (date(2026, 11, 27), Decimal::from(1)),
            (date(2026, 11, 30), Decimal::from(2)),
        ];
        assert_eq!(
            since(quotes.clone(), date(2026, 11, 28)),
            vec![(date(2026, 11, 30), Decimal::from(2))]
        );
        assert_eq!(
            since(quotes, date(2026, 12, 1)),
            vec![(date(2026, 11, 30), Decimal::from(2))]
        );
        assert!(since(Vec::new(), date(2026, 12, 1)).is_empty());
    }

    #[test]
    fn keeps_the_last_price_of_each_day() {
        let quotes = vec![
            (date(2026, 12, 2), Decimal::from(3)),
            (date(2026, 12, 1), Decimal::from(1)),
            (date(2026, 12, 2), Decimal::from(4)),
        ];
        assert_eq!(
            one_per_day(quotes),
            vec![
                (date(2026, 12, 1), Decimal::from(1)),
                (date(2026, 12, 2), Decimal::from(4)),
            ]
        );
    }
}
