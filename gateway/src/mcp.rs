//! The parts of the Model Context Protocol that both sides of the gate use.
//!
//! In July 2026 the protocol dropped its opening handshake. Agents and tools of both generations are
//! in use, so the gate speaks both: `2026-07-28`, and the handshake versions before it.

use serde_json::{Value, json};

pub const MODERN: &str = "2026-07-28";
/// Newest first.
pub const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

pub const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
pub const META_CLIENT: &str = "io.modelcontextprotocol/clientInfo";
pub const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
pub const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const UNKNOWN_METHOD: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const HEADER_MISMATCH: i64 = -32020;
pub const UNSUPPORTED_VERSION: i64 = -32022;

pub fn this_program() -> Value {
    json!({ "name": "keptgate", "title": "Kept", "version": env!("CARGO_PKG_VERSION") })
}

pub fn versions() -> Vec<&'static str> {
    std::iter::once(MODERN).chain(LEGACY).collect()
}

pub fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// A tool result that holds only text.
pub fn text(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

pub fn meta(version: &str) -> Value {
    json!({ META_VERSION: version, META_CLIENT: this_program(), META_CAPABILITIES: {} })
}
