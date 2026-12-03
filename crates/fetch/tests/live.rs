//! Real requests, one per source, to check that the providers did not change their API.
//! Ignored by default: `cargo test -p paraige-fetch -- --ignored`.

use std::str::FromStr;

use paraige_core::Decimal;
use paraige_core::model::{AssetType, PriceSource};
use paraige_core::price_fetch::{ApiKeys, FetchJob};
use paraige_fetch::Extensions;

fn job(source: PriceSource, code: &str, asset_type: AssetType, days: i64) -> FetchJob {
    let today = paraige_core::dates::today();
    FetchJob {
        asset_id: 1,
        source,
        code: code.to_string(),
        label: code.to_string(),
        asset_type,
        fine_weight_g: Some(Decimal::from_str("5.806").unwrap()),
        from: today.saturating_sub(jiff::Span::new().days(days)),
        to: today,
    }
}

fn check(job: FetchJob, keys: &ApiKeys) {
    let fetched = paraige_fetch::fetch(&paraige_fetch::agent(), &job, keys, &Extensions::default())
        .unwrap_or_else(|error| panic!("{:?} {}: {error:#}", job.source, job.code));
    assert!(!fetched.quotes.is_empty());
    assert!(
        fetched
            .quotes
            .iter()
            .all(|(_, price)| *price > Decimal::ZERO)
    );
    println!("{:?} {}: {:?}", job.source, job.code, fetched.quotes.last());
}

#[test]
#[ignore = "network"]
fn justetf() {
    check(
        job(PriceSource::JustEtf, "LU1681043599", AssetType::Etf, 14),
        &ApiKeys::default(),
    );
}

#[test]
#[ignore = "network"]
fn coingecko_symbol_and_history() {
    let job = job(PriceSource::CoinGecko, "BTC", AssetType::Crypto, 10);
    let fetched = paraige_fetch::fetch(
        &paraige_fetch::agent(),
        &job,
        &ApiKeys::default(),
        &Extensions::default(),
    )
    .unwrap();
    assert_eq!(fetched.resolved_code.as_deref(), Some("bitcoin"));
    assert!(fetched.quotes.len() >= 10);
}

#[test]
#[ignore = "network"]
fn metal_spot() {
    check(
        job(PriceSource::MetalSpot, "napoleon", AssetType::Gold, 0),
        &ApiKeys::default(),
    );
}

#[test]
#[ignore = "network"]
fn eodhd_demo_key_in_usd() {
    // "demo" works for a few US tickers only; the price is converted to EUR.
    let keys = ApiKeys {
        eodhd: Some("demo".to_string()),
        coingecko: None,
    };
    check(
        job(PriceSource::Eodhd, "MCD.US", AssetType::Stock, 14),
        &keys,
    );
}

#[test]
#[ignore = "network"]
fn script_goldfr_premium_included() {
    check(
        job(
            PriceSource::Script("goldfr".to_string()),
            "napoleon-or-20-francs-louis-or",
            AssetType::Gold,
            0,
        ),
        &ApiKeys::default(),
    );
    check(
        job(
            PriceSource::Script("goldfr".to_string()),
            "5-francs-semeuse",
            AssetType::Silver,
            0,
        ),
        &ApiKeys::default(),
    );
}

#[test]
#[ignore = "network"]
fn script_boursorama() {
    check(
        job(
            PriceSource::Script("boursorama".to_string()),
            "1rPMC",
            AssetType::Stock,
            0,
        ),
        &ApiKeys::default(),
    );
}
