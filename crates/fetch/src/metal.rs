//! gold-api.com: spot price of gold and silver in EUR, per troy ounce. No API key, no history.
//!
//! The price of an asset (a coin, a bar) is the spot price × its weight of fine metal: the
//! value of the metal, without the premium of the coin.

use anyhow::{Context as _, anyhow};
use paraige_core::Decimal;
use paraige_core::model::AssetType;
use paraige_core::price_fetch::FetchJob;
use serde::Deserialize;

use crate::{Fetched, http};

/// Grams in a troy ounce.
const GRAMS_PER_OUNCE: Decimal = Decimal::from_parts(311_034_768, 0, 0, false, 7);

pub fn fetch(agent: &ureq::Agent, job: &FetchJob) -> anyhow::Result<Fetched> {
    let symbol = match job.asset_type {
        AssetType::Gold => "XAU",
        AssetType::Silver => "XAG",
        other => anyhow::bail!("spot price: only for gold and silver, not {}", other.code()),
    };
    let grams = job
        .fine_weight_g
        .filter(|grams| *grams > Decimal::ZERO)
        .ok_or_else(|| anyhow!("unknown fine weight: set it on the asset"))?;
    let url = format!("https://api.gold-api.com/price/{symbol}/EUR");
    let per_ounce = parse_price(&http::get(agent, &url, &[])?)?;
    Ok(Fetched {
        quotes: vec![(job.to, unit_price(per_ounce, grams))],
        resolved_code: None,
    })
}

/// Price of `grams` of fine metal, rounded to the cent.
fn unit_price(per_ounce: Decimal, grams: Decimal) -> Decimal {
    (per_ounce * grams / GRAMS_PER_OUNCE).round_dp(2)
}

#[derive(Deserialize)]
struct Spot {
    currency: String,
    price: serde_json::Number,
}

/// `{"currency":"EUR","name":"Gold","price":3317.19,"symbol":"XAU",…}`.
fn parse_price(body: &str) -> anyhow::Result<Decimal> {
    let spot: Spot = serde_json::from_str(body).context("unexpected gold-api.com response")?;
    if spot.currency != "EUR" {
        anyhow::bail!("price in {}, EUR expected", spot.currency);
    }
    http::decimal(&spot.price)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn spot_price_times_fine_weight() {
        let body = r#"{"currency":"EUR","currencySymbol":"€","name":"Gold",
                       "price":3317.1928286349003,"symbol":"XAU"}"#;
        let per_ounce = parse_price(body).unwrap();
        assert_eq!(GRAMS_PER_OUNCE.to_string(), "31.1034768");
        // Napoléon 20 F: 5.806 g of gold.
        let napoleon = unit_price(per_ounce, Decimal::from_str("5.806").unwrap());
        assert_eq!(napoleon.to_string(), "619.21");
        // One ounce: the spot price.
        let ounce = unit_price(per_ounce, GRAMS_PER_OUNCE);
        assert_eq!(ounce.to_string(), "3317.19");
        assert!(parse_price(r#"{"currency":"USD","price":1}"#).is_err());
    }
}
