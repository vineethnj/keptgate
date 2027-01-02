//! The door for agents: an MCP server, and a small interface for the Python SDK.
//!
//! An agent proves who it is with its own key. It cannot reach the staff screens, which are on
//! another port and need a person's password.

use crate::console::Live;
use crate::engine::Engine;
use crate::mcp;
use crate::upstream::decode_header;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};
use std::time::Duration;

/// The name under which the program that runs the agents signs in. No agent can have it.
pub const ORCHESTRATOR: &str = "@orchestrator";

const LARGEST_REQUEST: usize = 1024 * 1024;

pub fn router(live: Live) -> Router {
    Router::new()
        .route("/mcp", post(serve_mcp))
        .route("/v1/check", post(check))
        .route("/v1/report", post(report))
        .route("/v1/new-task", post(new_task))
        .route("/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(LARGEST_REQUEST))
        .with_state(live)
}

fn reply(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], axum::Json(body)).into_response()
}

fn who(engine: &Engine, headers: &HeaderMap) -> Result<String, Response> {
    let refused = |status, why: &str| Err(reply(status, json!({ "error": why })));
    // Agents are not web pages. A request from one would be a page trying to use someone's browser.
    if headers.contains_key(header::ORIGIN) {
        return refused(StatusCode::FORBIDDEN, "Requests from web pages are not accepted.");
    }
    let key = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| {
        let (scheme, key) = v.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then_some(key.trim())
    });
    match key.map(|key| engine.store().agent_for_key(key)) {
        Some(Ok(Some(agent))) => Ok(agent),
        Some(Err(_)) => refused(StatusCode::SERVICE_UNAVAILABLE, "The gate cannot check keys now."),
        _ => {
            let mut response = reply(StatusCode::UNAUTHORIZED, json!({ "error": "This needs an agent's key." }));
            response.headers_mut().insert(header::WWW_AUTHENTICATE, header::HeaderValue::from_static("Bearer"));
            Err(response)
        }
    }
}

async fn serve_mcp(State(live): State<Live>, headers: HeaderMap, body: Bytes) -> Response {
    let engine = live.engine();
    let agent = match who(&engine, &headers) {
        Ok(agent) => agent,
        Err(refused) => return refused,
    };
    let bad = |id: &Value, code, why: &str| reply(StatusCode::BAD_REQUEST, mcp::error(id, code, why));
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return bad(&Value::Null, mcp::PARSE_ERROR, "This is not JSON.");
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return bad(&Value::Null, mcp::INVALID_REQUEST, "Send one request at a time.");
    };
    let id = match message.get("id") {
        None => return StatusCode::ACCEPTED.into_response(), // a notice that needs no reply
        Some(id) if id.is_string() || id.is_number() => id.clone(),
        Some(_) => return bad(&Value::Null, mcp::INVALID_REQUEST, "The id must be text or a number."),
    };
    let nothing = Map::new();
    let params = message.get("params").and_then(Value::as_object).unwrap_or(&nothing);
    let version = params.get("_meta").and_then(|m| m.get(mcp::META_VERSION));

    let modern = version.is_some();
    if let Some(version) = version {
        if let Err(refused) = check_modern(&headers, &id, method, params, version) {
            return *refused;
        }
    } else if let Some(sent) = headers.get("mcp-protocol-version") {
        let known = sent.to_str().is_ok_and(|v| mcp::LEGACY.contains(&v));
        if !known && method != "initialize" {
            return bad(&id, mcp::INVALID_REQUEST, "This protocol version is not supported.");
        }
    }

    let mut result = match method {
        "server/discover" => json!({
            "supportedVersions": mcp::versions(), "capabilities": { "tools": {} }, "ttlMs": 60_000, "cacheScope": "private",
        }),
        "initialize" if !modern => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let version = mcp::LEGACY.iter().find(|v| **v == asked).unwrap_or(&mcp::LEGACY[0]);
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": mcp::this_program() })
        }
        "ping" if !modern => json!({}),
        "tools/list" => {
            let mut list = json!({ "tools": engine.tools_for(&agent) });
            if modern {
                list["ttlMs"] = json!(60_000);
                list["cacheScope"] = json!("private");
            }
            list
        }
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return bad(&id, mcp::INVALID_PARAMS, "The tool's name is missing.");
            };
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            let hold = Duration::from_secs(engine.config.gate.hold_seconds);
            let name = engine.real_name(name);
            if engine.is_sdk(&name) {
                mcp::text("This tool runs inside the agent's own program, not here.", true)
            } else {
                engine.call(&agent, &name, args, hold).await.result
            }
        }
        _ => {
            let status = if modern { StatusCode::NOT_FOUND } else { StatusCode::OK };
            return reply(status, mcp::error(&id, mcp::UNKNOWN_METHOD, "Not supported"));
        }
    };
    if modern && let Some(result) = result.as_object_mut() {
        result.insert("resultType".into(), json!("complete"));
        let meta = result.entry("_meta").or_insert_with(|| json!({}));
        if let Some(meta) = meta.as_object_mut() {
            meta.insert(mcp::META_SERVER.into(), mcp::this_program());
        }
    }
    reply(StatusCode::OK, mcp::result(&id, result))
}

/// The 2026 protocol repeats the important parts in the headers, and they must agree with the body.
fn check_modern(headers: &HeaderMap, id: &Value, method: &str, params: &Map<String, Value>, version: &Value) -> Result<(), Box<Response>> {
    let refused = |error: Value| Err(Box::new(reply(StatusCode::BAD_REQUEST, error)));
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).and_then(decode_header);
    if version != mcp::MODERN {
        let mut error = mcp::error(id, mcp::UNSUPPORTED_VERSION, "Unsupported protocol version");
        error["error"]["data"] = json!({ "supported": mcp::versions(), "requested": version });
        return refused(error);
    }
    let name = params.get("name").and_then(Value::as_str);
    let agrees = header("mcp-protocol-version").as_deref() == Some(mcp::MODERN)
        && header("mcp-method").as_deref() == Some(method)
        && (method != "tools/call" || header("mcp-name").as_deref() == name);
    if !agrees {
        return refused(mcp::error(id, mcp::HEADER_MISMATCH, "The headers do not match the request."));
    }
    if !params.get("_meta").and_then(|m| m.get(mcp::META_CAPABILITIES)).is_some_and(Value::is_object) {
        return refused(mcp::error(id, mcp::INVALID_PARAMS, "The client's capabilities are missing."));
    }
    Ok(())
}

// ---------- The Python SDK ----------

async fn check(State(live): State<Live>, headers: HeaderMap, body: Bytes) -> Response {
    let engine = live.engine();
    let agent = match who(&engine, &headers) {
        Ok(agent) => agent,
        Err(refused) => return refused,
    };
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let Some(tool) = request.get("tool").and_then(Value::as_str) else {
        return reply(StatusCode::BAD_REQUEST, json!({ "error": "The tool's name is missing." }));
    };
    // Anything else would run at the gate, while the agent's program thinks that it did not.
    if !engine.is_sdk(tool) {
        return reply(StatusCode::OK, json!({ "verdict": "block", "reason": "This tool does not run through the SDK." }));
    }
    let hold = Duration::from_secs(engine.config.gate.hold_seconds);
    let outcome = engine.call(&agent, tool, request.get("args").cloned().unwrap_or(Value::Null), hold).await;
    let verdict = if outcome.waiting.is_some() {
        "ask"
    } else if outcome.run_with.is_some() {
        "allow"
    } else {
        "block"
    };
    let reason = outcome.result.pointer("/content/0/text").cloned().unwrap_or_default();
    let body = match outcome.run_with {
        Some(args) => json!({ "verdict": verdict, "action": outcome.event, "args": args }),
        None => json!({ "verdict": verdict, "action": outcome.event, "reason": reason, "request": outcome.waiting }),
    };
    reply(StatusCode::OK, body)
}

async fn report(State(live): State<Live>, headers: HeaderMap, body: Bytes) -> Response {
    let engine = live.engine();
    let agent = match who(&engine, &headers) {
        Ok(agent) => agent,
        Err(refused) => return refused,
    };
    let request: Value = serde_json::from_slice(&body).unwrap_or_default();
    let action = request.get("action").and_then(Value::as_i64).unwrap_or_default();
    match engine.report(&agent, action, request.get("result").unwrap_or(&Value::Null)) {
        Ok(()) => reply(StatusCode::OK, json!({})),
        Err(why) => reply(StatusCode::BAD_REQUEST, json!({ "error": why })),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTask {
    agents: Vec<String>,
    /// The words of the member of staff who started this, and nobody else's.
    request: Option<String>,
    /// Every tool that the work needs.
    tools: Option<Vec<String>>,
}

async fn new_task(State(live): State<Live>, headers: HeaderMap, body: Bytes) -> Response {
    let engine = live.engine();
    match who(&engine, &headers) {
        Ok(name) if name == ORCHESTRATOR => {
            // With a misspelled name, somebody would believe that a list of tools is in force.
            let begun = serde_json::from_slice::<NewTask>(&body).map_err(|e| e.to_string());
            match begun.and_then(|task| engine.new_task(&task.agents, task.request.as_deref(), task.tools.as_deref())) {
                Ok(()) => reply(StatusCode::OK, json!({})),
                Err(why) => reply(StatusCode::BAD_REQUEST, json!({ "error": why })),
            }
        }
        // If an agent could do this, it could shake off the label of what it has read.
        Ok(_) => reply(StatusCode::FORBIDDEN, json!({ "error": "An agent cannot start a new task." })),
        Err(refused) => refused,
    }
}
