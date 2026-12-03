//! justetf.com: ETF prices in EUR by ISIN, with full history. No API key.
//!
//! Not an official API (the JSON behind the justETF charts), but stable and used by the Kotlin
//! app for years. Week-ends repeat the last closing price.

use anyhow::Context as _;
use paraige_core::price_fetch::FetchJob;
use paraige_core::{Date, Decimal};
use serde::Deserialize;

use crate::{Fetched, http, one_per_day, since};

pub fn fetch(agent: &ureq::Agent, job: &FetchJob) -> anyhow::Result<Fetched> {
    // A few days more: a range of one day may have no quote yet.
    let from = job
        .from
        .min(job.to.saturating_sub(jiff::Span::new().days(7)));
    let url = format!(
        "https://www.justetf.com/api/etfs/{}/performance-chart?locale=fr&dateFrom={from}\
         &dateTo={}&currency=EUR&valuesType=MARKET_VALUE&reduceData=false&includeDividends=false",
        http::encode(&job.code),
        job.to,
    );
    let body = http::get(agent, &url, &[])?;
    let quotes = since(parse_chart(&body)?, job.from);
    Ok(Fetched {
        quotes,
        resolved_code: None,
    })
}

#[derive(Deserialize)]
struct Chart {
    series: Vec<Point>,
}

#[derive(Deserialize)]
struct Point {
    date: String,
    value: Raw,
}

#[derive(Deserialize)]
struct Raw {
    raw: serde_json::Number,
}

/// `{"series":[{"date":"2026-11-30","value":{"raw":699.44,…}},…],…}`.
fn parse_chart(body: &str) -> anyhow::Result<Vec<(Date, Decimal)>> {
    let chart: Chart = serde_json::from_str(body).context("unexpected justETF response")?;
    let mut quotes = Vec::with_capacity(chart.series.len());
    for point in chart.series {
        let date: Date = point
            .date
            .parse()
            .with_context(|| format!("unreadable date {:?}", point.date))?;
        quotes.push((date, http::decimal(&point.value.raw)?));
    }
    Ok(one_per_day(quotes))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn reads_the_series() {
        let body = r#"{"latestQuote":{"raw":706.01},"series":[
            {"date":"2026-11-30","value":{"raw":699.44,"localized":"699,44"}},
            {"date":"2026-12-01","value":{"raw":706.01,"localized":"706,01"}}]}"#;
        let quotes = parse_chart(body).unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[1].0, date(2026, 12, 1));
        assert_eq!(quotes[1].1.to_string(), "706.01");
    }

    #[test]
    fn rejects_an_unexpected_body() {
        assert!(parse_chart("<html>").is_err());
        assert!(parse_chart(r#"{"series":[{"date":"hier","value":{"raw":1}}]}"#).is_err());
    }
}
