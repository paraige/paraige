//! The MCP messages this server answers (JSON-RPC 2.0, one message per line): `initialize`,
//! `ping`, `tools/list`, `tools/call`. Notifications (no `id`) need no answer.

use serde_json::{Value, json};

use crate::server::Server;
use crate::tools;

/// Protocol versions understood, newest first. The client's is used when it is one of them.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Paraige is a personal wealth tracker. These read-only tools give the \
household's accounts, assets, loans, transactions, cash flow and recaps. Amounts are decimal \
strings in the answer's reference_currency (every total, converted at the European Central Bank \
rate of its day), except where an item gives its own currency (an account's balance, a \
transaction, a loan); dates are ISO (YYYY-MM-DD), months YYYY-MM. Owners, accounts and \
categories can be given by name or id (see list_owners, list_accounts, list_categories). \
Prefer the aggregated tools (overview, cash_flow, recap, spending) to adding up transactions \
yourself. For what can be spent or bought, use overview.liquidity.available_now: money on \
blocked accounts (term deposits, retirement savings) is not available before its date, and \
investments or goods are not cash.";

/// The answer to one line, or `None` for a notification.
pub fn handle(server: &mut Server, line: &str) -> Option<Value> {
    let message: Value = match serde_json::from_str(line) {
        Ok(message) => message,
        Err(error) => return Some(error_response(Value::Null, -32700, &error.to_string())),
    };
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    // A notification ("notifications/initialized"…), or a response to nothing we asked.
    let id = id?;
    let result = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools::definitions() })),
        "tools/call" => Ok(call(server, &params)),
        _ => Err((-32601, format!("unknown method {method}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error_response(id, code, &message),
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn initialize(params: &Value) -> Value {
    let asked = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|version| **version == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "paraige",
            "title": "Paraige",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": INSTRUCTIONS,
    })
}

/// A tool call: its JSON result as structured content and as text; a failure is a result with
/// `isError` (the assistant reads the message), not a protocol error.
fn call(server: &mut Server, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
    match server.call(name, &arguments) {
        // Structured content must be a JSON object: an array or a value is wrapped.
        Ok(result) => {
            let result = if result.is_object() {
                result
            } else {
                json!({ "result": result })
            };
            json!({
            "content": [{ "type": "text", "text": result.to_string() }],
            "structuredContent": result,
            "isError": false,
            })
        }
        Err(message) => {
            log::info!("tool {name}: refused or failed");
            json!({
                "content": [{ "type": "text", "text": message }],
                "isError": true,
            })
        }
    }
}
