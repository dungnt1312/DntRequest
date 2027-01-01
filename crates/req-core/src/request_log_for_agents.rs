//! A row of the request log as a tool may give it to an agent. The user's Monitor shows what the hooks did and how the request
//! left them; for an agent that would be the answer to a question about a secret (`hook_output_for_agents`). So the rows of
//! requests that hooks sent are left out (`LogFilter::for_agents`), and of the others what a hook can change is.

use crate::hook_output_for_agents::error_for_agents;
use crate::request_captures::captures_for_agents;
use crate::imported_request_literals::is_credential_name;
use crate::request_log_query::{LogDetail, LogRow};
use crate::response_credential_headers::{REDACTED, is_hidden_header, redact_credentials};
use anyhow::Result;
use serde_json::{Value, json};

const CHANGED: &str = "(not shown: hooks ran around this request, and what they made of it only the user can see)";

pub(crate) fn row_json(row: &LogRow) -> Result<Value> {
    let mut out = serde_json::to_value(row)?;
    let Some(fields) = out.as_object_mut() else { return Ok(out) };
    if row.caller == "mcp" {
        // Which other agents there are is not for an agent to know.
        fields.remove("caller_detail");
    }
    for field in ["hook_count", "hook_error", "send_id", "parent_send_id", "sent_by_hook"] {
        fields.remove(field);
    }
    fields.insert("error".into(), json!(row.error.as_deref().map(error_for_agents)));
    if row.hook_count > 0 {
        for field in ["method", "url", "host"] {
            fields.insert(field.into(), json!(CHANGED));
        }
        fields.remove("request_bytes");
    }
    Ok(out)
}

/// `None` also when a hook may have changed it.
pub(crate) fn request_body(detail: &LogDetail) -> Option<&str> {
    detail.request_body.as_deref().filter(|_| detail.row.hook_count == 0)
}

/// What the user typed into a header is no declared secret either: also `Cookie`, and every name that sounds like a
/// credential.
fn headers_json(headers: &[(String, String)]) -> Value {
    let hidden = |key: &str| !is_hidden_header(key) && (key.trim().eq_ignore_ascii_case("cookie") || is_credential_name(key));
    redact_credentials(headers).iter().map(|(key, value)| json!({"key": key, "value": if hidden(key) { REDACTED } else { value }})).collect()
}

/// Of the request and of the answer, without credentials; `null` for those a hook may have changed.
pub(crate) fn header_lists(detail: &LogDetail) -> [(&'static str, Value); 2] {
    let of_request = if detail.row.hook_count == 0 { headers_json(&detail.request_headers) } else { Value::Null };
    [("request_headers", of_request), ("response_headers", headers_json(&detail.response_headers))]
}

pub(crate) fn captures_json(detail: &LogDetail) -> Value {
    json!(captures_for_agents(&detail.captures))
}
