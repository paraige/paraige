//! The real binary over stdio, on a temporary database: the MCP handshake, the list of tools, a
//! call, the refusal when the assistant is turned off. Nothing but JSON-RPC lines on stdout.

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Command, Stdio};

use paraige_core::model::{AccountType, NewAccount, NewTx};
use paraige_core::ownership::sole_owner;
use paraige_core::settings::Settings;
use paraige_core::{Decimal, Money};
use paraige_store::{Db, accounts, owners, settings, txs};
use serde_json::{Value, json};

/// A database with one owner, one account, one transaction; the assistant on or off.
fn database(dir: &std::path::Path, enabled: bool) -> std::path::PathBuf {
    let path = dir.join("paraige.db");
    let db = Db::open(&path).unwrap();
    db.write(|conn| {
        let owner = owners::insert(conn, "Camille")?;
        let account = accounts::insert(
            conn,
            &NewAccount {
                owners: sole_owner(owner),
                bank_id: None,
                name: "Compte".into(),
                account_type: AccountType::Checking,
                iban: None,
                currency: "EUR".into(),
                opened_on: None,
                closed_on: None,
                interest_rate: Decimal::ZERO,
                blocked_until: None,
            },
        )?;
        let date = jiff::civil::date(2026, 11, 5);
        let amount = Money::from_cents(-4_200);
        txs::insert_many(
            conn,
            &[NewTx {
                account_id: account,
                booking_date: date,
                value_date: None,
                amount,
                currency: "EUR".into(),
                category_id: None,
                description: "CB LIBRAIRIE".into(),
                raw_description: None,
                external_id: None,
                fingerprint: "fp".into(),
                import_batch_id: None,
            }],
        )?;
        let prefs = Settings {
            mcp_enabled: enabled,
            ..Default::default()
        };
        settings::save(conn, &prefs)
    })
    .unwrap();
    path
}

/// Sends the lines, returns the answers (one per request with an id).
fn session(db: &std::path::Path, lines: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_paraige-mcp"))
        .arg("--db")
        .arg(db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for line in lines {
        writeln!(stdin, "{line}").unwrap();
    }
    drop(stdin); // end of input: the server stops
    let answers: Vec<Value> = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| {
            let line = line.unwrap();
            serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON on stdout: {line}"))
        })
        .collect();
    assert!(child.wait().unwrap().success());
    answers
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

#[test]
fn handshake_list_and_call() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(dir.path(), true);
    let answers = session(
        &db,
        &[
            request(
                1,
                "initialize",
                json!({ "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
            ),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            request(2, "tools/list", json!({})),
            request(
                3,
                "tools/call",
                json!({ "name": "search_transactions", "arguments": { "text": "librairie" } }),
            ),
            request(4, "nope", json!({})),
        ],
    );
    // The notification gets no answer.
    assert_eq!(answers.len(), 4);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "paraige");
    let tools = answers[1]["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "recap"));
    let result = &answers[2]["result"];
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"]["count"], 1);
    assert_eq!(
        result["structuredContent"]["transactions"][0]["amount"],
        "-42"
    );
    assert_eq!(answers[3]["error"]["code"], -32601);
    // The access is noted for the Settings page.
    assert!(dir.path().join("logs/paraige-mcp.last").exists());
}

#[test]
fn turned_off_in_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let db = database(dir.path(), false);
    let answers = session(
        &db,
        &[request(
            1,
            "tools/call",
            json!({ "name": "overview", "arguments": {} }),
        )],
    );
    assert_eq!(answers[0]["result"]["isError"], true);
    let message = answers[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("turned off"), "{message}");
}

#[test]
fn refused_when_the_database_needs_a_password() {
    // RUST/30: in password mode, the server has no key (it is never in the keyring).
    let dir = tempfile::tempdir().unwrap();
    let db = database(dir.path(), true);
    let key_file = paraige_store::encryption::KeyFile {
        version: 1,
        db_id: "test".into(),
        mode: paraige_store::encryption::Mode::Password,
        envelope: None,
        locale: None,
        theme: None,
    };
    key_file
        .write(&paraige_store::encryption::key_file_path(&db))
        .unwrap();
    let answers = session(
        &db,
        &[request(
            1,
            "tools/call",
            json!({ "name": "overview", "arguments": {} }),
        )],
    );
    assert_eq!(answers[0]["result"]["isError"], true);
    let message = answers[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("password"), "{message}");
}
