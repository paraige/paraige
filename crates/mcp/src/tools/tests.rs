//! Every tool on a synthetic snapshot; "aggregates only" leaks no label.

use jiff::civil::date;
use paraige_core::model::{AccountType, AssetType, TradeSide};
use paraige_core::settings::Settings;
use paraige_core::snapshot::Snapshot;
use paraige_core::test_support::SnapshotBuilder;
use serde_json::{Value, json};

use super::{Context, call, definitions};

fn snapshot() -> Snapshot {
    SnapshotBuilder::new()
        .owner(1, "Camille")
        .owner(2, "Thomas")
        .account(1, 1, AccountType::Checking)
        .account(2, 2, AccountType::Savings)
        .account_blocked(2, date(2031, 6, 30))
        .balance(1, date(2026, 11, 30), 250_000)
        .balance(2, date(2026, 11, 30), 1_200_000)
        .category(1, "Salaire")
        .category_flags(1, false, true, false)
        .category(2, "Courses")
        .category(3, "Énergie")
        .category_flags(3, true, false, false)
        .tx_desc(1, date(2026, 11, 2), 300_000, Some(1), "VIR SALAIRE")
        .tx_desc(1, date(2026, 11, 5), -8_450, Some(2), "CB MARCHE DU PORT")
        .tx_desc(1, date(2026, 11, 8), -12_000, Some(3), "PRLV ENERGIE PLUS")
        .tx_desc(1, date(2025, 11, 5), -6_000, Some(2), "CB MARCHE DU PORT")
        .asset(1, AssetType::Etf, "ETF World")
        .trade(1, 1, date(2025, 1, 2), TradeSide::Buy, "10", "100")
        .price(1, date(2026, 11, 30), "120")
        .loan(1, &[(1, 10_000)], 1_200_000, "0.02", date(2025, 1, 2), 120)
        .build()
}

fn run(name: &str, args: Value, aggregates_only: bool) -> Result<Value, String> {
    let s = snapshot();
    let settings = Settings::default();
    let cx = Context {
        s: &s,
        settings: &settings,
        today: date(2026, 12, 2),
        aggregates_only,
    };
    call(name, &args, &cx)
}

#[test]
fn every_tool_answers() {
    let args = |name: &str| match name {
        "spending" => json!({ "from": "2025-01-01", "to": "2026-11-30" }),
        "account_history" => json!({ "account": "1" }),
        _ => json!({}),
    };
    for definition in definitions() {
        let name = definition["name"].as_str().unwrap();
        let answer = run(name, args(name), false);
        assert!(answer.is_ok(), "{name}: {answer:?}");
        // MCP structured content must be an object, never an array.
        assert!(answer.unwrap().is_object(), "{name}: not an object");
        // Every schema is an object with properties.
        assert_eq!(definition["inputSchema"]["type"], "object", "{name}");
    }
}

#[test]
fn amounts_and_filters() {
    let overview = run("overview", json!({}), false).unwrap();
    // 2 500 + 12 000 + 10 × 120 − loan.
    assert_eq!(overview["net_worth"]["gross"], "15700");
    // Thomas's savings account is blocked until 2031: not available now.
    assert_eq!(overview["liquidity"]["available_now"], "2500");
    assert_eq!(overview["liquidity"]["blocked_total"], "12000");
    assert_eq!(
        overview["liquidity"]["blocked_accounts"][0]["blocked_until"],
        "2031-06-30"
    );
    assert_eq!(overview["liquidity"]["investments_to_sell"], "1200");
    let thomas = run("overview", json!({ "owner": "thomas" }), false).unwrap();
    assert_eq!(thomas["net_worth"]["gross"], "12000");
    assert!(run("overview", json!({ "owner": "Nobody" }), false).is_err());

    let by_month = run(
        "spending",
        json!({ "from": "2025-11-01", "to": "2026-11-30", "group_by": "month", "categories": ["courses"] }),
        false,
    )
    .unwrap();
    let groups = by_month["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1]["spent"], "84.5");

    let found = run("search_transactions", json!({ "text": "marche" }), false).unwrap();
    assert_eq!(found["count"], 2);
    assert_eq!(found["transactions"][0]["label"], "CB MARCHE DU PORT");
    assert_eq!(found["transactions"][0]["date"], "2026-11-05");

    let flow = run("cash_flow", json!({ "month": "2026-11" }), false).unwrap();
    assert_eq!(flow["money_in"], "3000");
    assert!(run("cash_flow", json!({ "month": "novembre" }), false).is_err());
}

/// Walks a JSON value: true when an object has one of these keys.
fn has_key(value: &Value, keys: &[&str]) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(key, value)| keys.contains(&key.as_str()) || has_key(value, keys)),
        Value::Array(items) => items.iter().any(|item| has_key(item, keys)),
        _ => false,
    }
}

#[test]
fn aggregates_only_shares_no_label_nor_transaction() {
    for definition in definitions() {
        let name = definition["name"].as_str().unwrap();
        let args = match name {
            "spending" => json!({ "from": "2025-01-01", "to": "2026-11-30" }),
            "account_history" => json!({ "account": "1" }),
            _ => json!({}),
        };
        let answer = run(name, args, true).unwrap();
        assert!(
            !has_key(&answer, &["label", "transactions", "debits"]),
            "{name} leaks: {answer}"
        );
    }
    // The summary is still there.
    let found = run("search_transactions", json!({ "text": "marche" }), true).unwrap();
    assert_eq!(found["count"], 2);
}
