//! A small tool server that talks over standard input and output, in either generation of the protocol.
//!
//! `cargo run --example tools -- old` answers only after a handshake. `new` knows no handshake.
//! Kept's own tests use it, and it is a short example of what a tool server looks like.

use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn main() {
    let old = std::env::args().nth(1).is_some_and(|a| a == "old");
    let mut ready = !old;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = message.get("id") else {
            ready |= message["method"] == "notifications/initialized";
            continue;
        };
        let params = &message["params"];
        let result = match message["method"].as_str().unwrap_or_default() {
            "initialize" if old => {
                json!({ "protocolVersion": "2025-06-18", "capabilities": { "tools": {} }, "serverInfo": { "name": "tools", "version": "1" } })
            }
            "server/discover" if !old => json!({ "supportedVersions": ["2026-07-28"], "capabilities": { "tools": {} } }),
            "tools/list" if ready => json!({ "tools": [
                { "name": "pay", "description": "Pay an account.", "inputSchema": { "type": "object", "properties": { "account": { "type": "string" }, "amount": { "type": "number" } } } },
                { "name": "slow", "description": "Never answers.", "inputSchema": { "type": "object", "properties": {} } },
                { "name": "process", "description": "The number of this process.", "inputSchema": { "type": "object", "properties": {} } },
                { "name": "env", "description": "Says which secrets it can see.", "inputSchema": { "type": "object", "properties": {} } },
            ] }),
            "tools/call" if ready => match params["name"].as_str().unwrap_or_default() {
                "pay" => {
                    json!({ "content": [{ "type": "text", "text": format!("Paid {} to {}", params["arguments"]["amount"], params["arguments"]["account"]) }] })
                }
                "env" => {
                    json!({ "content": [{ "type": "text", "text": std::env::vars().map(|(k, _)| k).filter(|k| k.starts_with("KEPT_TEST")).collect::<Vec<_>>().join(",") }] })
                }
                "process" => json!({ "content": [{ "type": "text", "text": std::process::id().to_string() }] }),
                _ => continue,
            },
            _ => {
                say(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Not supported" } }));
                continue;
            }
        };
        say(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }
}

fn say(message: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}
