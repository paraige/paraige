//! coingecko.com: crypto prices in EUR. API key optional (free "Demo" key: higher limits).
//! History: the last 365 days.
//!
//! CoinGecko identifies a coin by an id ("bitcoin"), not by its symbol ("BTC"): an asset whose
//! code has upper case letters is a symbol, looked up once; the id found is then saved on the
//! asset (`Fetched::resolved_code`). Ids are always lower case.

use anyhow::{Context as _, anyhow};
use paraige_core::price_fetch::FetchJob;
use paraige_core::{Date, Decimal};
use serde::Deserialize;

use crate::{Fetched, http, one_per_day};

const API: &str = "https://api.coingecko.com/api/v3";

pub fn fetch(agent: &ureq::Agent, job: &FetchJob, key: Option<&str>) -> anyhow::Result<Fetched> {
    let headers: Vec<(&str, &str)> = key
        .map(|key| ("x-cg-demo-api-key", key))
        .into_iter()
        .collect();
    let (id, resolved_code) = if is_symbol(&job.code) {
        let url = format!("{API}/search?query={}", http::encode(&job.code));
        let id = parse_search(&http::get(agent, &url, &headers)?, &job.code)?;
        (id.clone(), Some(id))
    } else {
        (job.code.clone(), None)
    };

    let quotes = if job.from >= job.to {
        let url = format!(
            "{API}/simple/price?ids={}&vs_currencies=eur",
            http::encode(&id)
        );
        let price = parse_price(&http::get(agent, &url, &headers)?, &id)?;
        vec![(job.to, price)]
    } else {
        // The free API keeps one year of history.
        let days = (job.to - job.from).get_days().clamp(1, 364) + 1;
        let url = format!(
            "{API}/coins/{}/market_chart?vs_currency=eur&days={days}&interval=daily",
            http::encode(&id)
        );
        parse_chart(&http::get(agent, &url, &headers)?)?
    };
    Ok(Fetched {
        quotes,
        resolved_code,
    })
}

/// "BTC" is a symbol; "bitcoin", "fetch-ai" are ids.
fn is_symbol(code: &str) -> bool {
    code.chars().any(|c| c.is_ascii_uppercase())
}

#[derive(Deserialize)]
struct Search {
    coins: Vec<Coin>,
}

#[derive(Deserialize)]
struct Coin {
    id: String,
    symbol: String,
    market_cap_rank: Option<u32>,
}

/// Id of the coin with this exact symbol and the best market cap rank.
fn parse_search(body: &str, symbol: &str) -> anyhow::Result<String> {
    let search: Search = serde_json::from_str(body).context("unexpected CoinGecko response")?;
    search
        .coins
        .into_iter()
        .filter(|coin| coin.symbol.eq_ignore_ascii_case(symbol))
        .min_by_key(|coin| coin.market_cap_rank.unwrap_or(u32::MAX))
        .map(|coin| coin.id)
        .ok_or_else(|| anyhow!("no CoinGecko coin with the symbol {symbol:?}"))
}

/// `{"bitcoin":{"eur":55256}}`.
fn parse_price(body: &str, id: &str) -> anyhow::Result<Decimal> {
    let value: serde_json::Value =
        serde_json::from_str(body).context("unexpected CoinGecko response")?;
    let number = value
        .get(id)
        .and_then(|coin| coin.get("eur"))
        .and_then(serde_json::Value::as_number)
        .ok_or_else(|| anyhow!("no price for {id:?}: check the CoinGecko id"))?;
    http::decimal(number)
}

#[derive(Deserialize)]
struct Chart {
    /// [milliseconds since 1970 (UTC), price].
    prices: Vec<(i64, serde_json::Number)>,
}

/// `{"prices":[[1795824000000,0.1355],…],…}`: one point per day at midnight UTC, the last one
/// is now. One price per day, the last one.
fn parse_chart(body: &str) -> anyhow::Result<Vec<(Date, Decimal)>> {
    let chart: Chart = serde_json::from_str(body).context("unexpected CoinGecko response")?;
    let mut quotes = Vec::with_capacity(chart.prices.len());
    for (millis, price) in chart.prices {
        let date = jiff::Timestamp::from_millisecond(millis)
            .context("unreadable time")?
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        quotes.push((date, http::decimal(&price)?));
    }
    Ok(one_per_day(quotes))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn finds_the_id_of_a_symbol() {
        let body = r#"{"coins":[
            {"id":"fetchr-2","symbol":"FETCHR","market_cap_rank":8669},
            {"id":"fake-fet","symbol":"FET","market_cap_rank":null},
            {"id":"fetch-ai","symbol":"FET","market_cap_rank":125}]}"#;
        assert_eq!(parse_search(body, "FET").unwrap(), "fetch-ai");
        assert!(parse_search(body, "XYZ").is_err());
        assert!(is_symbol("BTC"));
        assert!(!is_symbol("injective-protocol"));
    }

    #[test]
    fn reads_the_price_and_the_chart() {
        let price = parse_price(r#"{"bitcoin":{"eur":55256.5}}"#, "bitcoin").unwrap();
        assert_eq!(price.to_string(), "55256.5");
        assert!(parse_price(r#"{}"#, "bitcoin").is_err());

        // 2026-11-30 00:00 UTC, 2026-12-01 00:00 UTC, 2026-12-01 05:35 UTC.
        let body = r#"{"prices":[[1795996800000,0.1319],[1796083200000,0.1352],
                                 [1796103300000,0.1360]],"market_caps":[]}"#;
        let quotes = parse_chart(body).unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].0, date(2026, 11, 30));
        assert_eq!(quotes[1], (date(2026, 12, 1), "0.1360".parse().unwrap()));
    }
}
