//! api.frankfurter.dev: daily exchange rates of the European Central Bank. No API key.

use std::collections::BTreeMap;

use anyhow::Context as _;
use paraige_core::{Date, Decimal};
use serde::Deserialize;

use crate::http;

/// EUR value of one unit of `currency`, per day, between `from` and `to` (working days only).
pub fn rates_to_eur(
    agent: &ureq::Agent,
    currency: &str,
    from: Date,
    to: Date,
) -> anyhow::Result<Vec<(Date, Decimal)>> {
    // A week earlier: `from` may be a week-end or a holiday.
    let start = from.saturating_sub(jiff::Span::new().days(7));
    let url = format!(
        "https://api.frankfurter.dev/v1/{start}..{to}?base={}&symbols=EUR",
        http::encode(currency)
    );
    parse_rates(&http::get(agent, &url, &[])?)
}

#[derive(Deserialize)]
struct Rates {
    rates: BTreeMap<String, BTreeMap<String, serde_json::Number>>,
}

/// `{"base":"USD","rates":{"2026-11-28":{"EUR":0.9168},…}}`, sorted by date.
fn parse_rates(body: &str) -> anyhow::Result<Vec<(Date, Decimal)>> {
    let rates: Rates = serde_json::from_str(body).context("unexpected Frankfurter response")?;
    let mut result = Vec::new();
    for (day, values) in rates.rates {
        let date: Date = day
            .parse()
            .with_context(|| format!("unreadable date {day:?}"))?;
        if let Some(rate) = values.get("EUR") {
            result.push((date, http::decimal(rate)?));
        }
    }
    if result.is_empty() {
        anyhow::bail!("no exchange rate returned");
    }
    Ok(result)
}

/// Rate of `date`, else of the closest earlier day, else the first one. `rates` is sorted.
pub fn rate_on(rates: &[(Date, Decimal)], date: Date) -> Decimal {
    rates
        .iter()
        .rev()
        .find(|(day, _)| *day <= date)
        .or(rates.first())
        .map_or(Decimal::ONE, |(_, rate)| *rate)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;

    #[test]
    fn reads_the_rates_and_finds_the_one_of_a_day() {
        let body = r#"{"amount":1.0,"base":"USD","start_date":"2026-11-27","end_date":"2026-12-01",
            "rates":{"2026-12-01":{"EUR":0.91684},"2026-11-27":{"EUR":0.92}}}"#;
        let rates = parse_rates(body).unwrap();
        assert_eq!(rates[0].0, date(2026, 11, 27));
        let dec = |text| Decimal::from_str(text).unwrap();
        // Saturday: Friday's rate.
        assert_eq!(rate_on(&rates, date(2026, 11, 28)), dec("0.92"));
        assert_eq!(rate_on(&rates, date(2026, 12, 2)), dec("0.91684"));
        // Before the first: the first.
        assert_eq!(rate_on(&rates, date(2026, 11, 1)), dec("0.92"));
    }
}
