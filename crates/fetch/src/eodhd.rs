//! eodhd.com: end-of-day prices of stocks, ETF, funds and indices worldwide. API key needed
//! (free plan: 20 requests per day, one year of history).
//!
//! Codes are `TICKER.EXCHANGE`: "MC.PA" (Paris), "AAPL.US", "SAP.XETRA", "GSPC.INDX".
//! Prices are in the currency of the exchange, converted to EUR with the ECB rates.

use anyhow::{Context as _, anyhow};
use paraige_core::price_fetch::FetchJob;
use paraige_core::{Date, Decimal};
use serde::Deserialize;

use crate::{Fetched, frankfurter, http, one_per_day, since};

pub fn fetch(agent: &ureq::Agent, job: &FetchJob, key: Option<&str>) -> anyhow::Result<Fetched> {
    let key = key.ok_or_else(|| anyhow!("no EODHD API key: add it in Settings › Prices"))?;
    let currency = exchange_currency(&job.code)?;
    // Free plan: one year of history.
    let from = job
        .from
        .max(job.to.saturating_sub(jiff::Span::new().days(365)));
    let window = from.min(job.to.saturating_sub(jiff::Span::new().days(7)));
    let url = format!(
        "https://eodhd.com/api/eod/{}?api_token={}&fmt=json&from={window}&to={}",
        http::encode(&job.code),
        http::encode(key),
        job.to,
    );
    let quotes = since(parse_eod(&http::get(agent, &url, &[])?)?, from);
    let quotes = match currency {
        Currency::Eur | Currency::Points => quotes,
        Currency::Other { code, per_unit } => {
            let first = quotes.first().map_or(job.to, |(date, _)| *date);
            let rates = frankfurter::rates_to_eur(agent, code, first, job.to)?;
            quotes
                .into_iter()
                .map(|(date, price)| {
                    let eur = price / per_unit * frankfurter::rate_on(&rates, date);
                    (date, eur.round_dp(4))
                })
                .collect()
        }
    };
    Ok(Fetched {
        quotes,
        resolved_code: None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Currency {
    Eur,
    /// An index: points, not money.
    Points,
    /// `per_unit`: 100 for prices in pence (London).
    Other {
        code: &'static str,
        per_unit: Decimal,
    },
}

/// Currency of the prices, from the exchange suffix of the code.
fn exchange_currency(code: &str) -> anyhow::Result<Currency> {
    let exchange = code
        .rsplit_once('.')
        .map(|(_, exchange)| exchange.to_ascii_uppercase())
        .ok_or_else(|| anyhow!("code {code:?} has no exchange: e.g. MC.PA, AAPL.US"))?;
    let other = |code| Currency::Other {
        code,
        per_unit: Decimal::ONE,
    };
    Ok(match exchange.as_str() {
        "PA" | "AS" | "BR" | "LS" | "MI" | "MC" | "XETRA" | "F" | "BE" | "DU" | "HM" | "HA"
        | "MU" | "STU" | "VI" | "HE" | "IR" | "LU" | "AT" | "EUFUND" => Currency::Eur,
        "INDX" => Currency::Points,
        "US" => other("USD"),
        "SW" => other("CHF"),
        "TO" | "V" => other("CAD"),
        "LSE" => Currency::Other {
            code: "GBP",
            per_unit: Decimal::ONE_HUNDRED,
        },
        _ => anyhow::bail!("exchange {exchange:?}: currency unknown to Paraige"),
    })
}

#[derive(Deserialize)]
struct Day {
    date: String,
    close: serde_json::Number,
}

/// `[{"date":"2026-12-01","open":274.96,…,"close":271.82,…},…]`.
fn parse_eod(body: &str) -> anyhow::Result<Vec<(Date, Decimal)>> {
    let days: Vec<Day> = serde_json::from_str(body).context("unexpected EODHD response")?;
    let mut quotes = Vec::with_capacity(days.len());
    for day in days {
        let date: Date = day
            .date
            .parse()
            .with_context(|| format!("unreadable date {:?}", day.date))?;
        quotes.push((date, http::decimal(&day.close)?));
    }
    Ok(one_per_day(quotes))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn reads_the_closing_prices() {
        let body = r#"[{"date":"2026-11-30","open":280.99,"close":278.42,"volume":4886100},
                       {"date":"2026-12-01","open":274.96,"close":271.82,"volume":4424684}]"#;
        let quotes = parse_eod(body).unwrap();
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0], (date(2026, 11, 30), "278.42".parse().unwrap()));
        assert!(parse_eod("Ticker Not Found.").is_err());
    }

    #[test]
    fn currency_from_the_exchange() {
        assert_eq!(exchange_currency("MC.PA").unwrap(), Currency::Eur);
        assert_eq!(exchange_currency("sap.xetra").unwrap(), Currency::Eur);
        assert_eq!(exchange_currency("GSPC.INDX").unwrap(), Currency::Points);
        assert_eq!(
            exchange_currency("AAPL.US").unwrap(),
            Currency::Other {
                code: "USD",
                per_unit: Decimal::ONE
            }
        );
        let Currency::Other { code, per_unit } = exchange_currency("VOD.LSE").unwrap() else {
            panic!("London is in pence");
        };
        assert_eq!((code, per_unit), ("GBP", Decimal::ONE_HUNDRED));
        assert!(exchange_currency("AAPL").is_err());
        assert!(exchange_currency("X.KO").is_err());
    }
}
