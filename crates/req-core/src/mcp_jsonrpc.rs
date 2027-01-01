//! JSON-RPC 2.0 message helpers shared by the MCP client and server.

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

/// Protocol revision this app speaks.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

pub fn notification(method: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": method})
}

pub fn response(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// `None` when `message` is not the response to request `id` (notification, server request,
/// stale answer); otherwise its result, or its error as `Err`.
pub fn response_for(message: &Value, id: u64) -> Option<Result<Value>> {
    if message["id"].as_u64() != Some(id) || message.get("method").is_some() {
        return None;
    }
    if let Some(error) = message.get("error").filter(|e| !e.is_null()) {
        let text = error["message"].as_str().unwrap_or("unknown error");
        return Some(Err(anyhow!("MCP server reported error {}: {text}", error["code"])));
    }
    Some(message.get("result").cloned().ok_or_else(|| anyhow!("the MCP response has no \"result\"")))
}

/// Answer to a request the server sends to us: only `ping` is supported.
pub fn reply_to_server_request(message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    Some(match message.get("method")?.as_str()? {
        "ping" => response(id, json!({})),
        _ => error_response(id, METHOD_NOT_FOUND, "method not supported by client"),
    })
}
