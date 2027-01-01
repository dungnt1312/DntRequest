//! What `send_request` answers: built from the masked record only, never from the raw response. A long body is
//! answered in pages; the rest waits for `read_response_body`.

use crate::agent_response_store::keep_response;
use crate::api_tool_registry::ToolContext;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::request_captures::captures_for_agents;
use crate::send_record::MaskedSendRecord;
use anyhow::Result;
use serde_json::{Value, json};

pub(crate) const MAX_BODY_CHARS: usize = 20_000;

/// The text cut to `MAX_BODY_CHARS`, and whether something was cut.
pub(crate) fn capped(text: &str) -> (&str, bool) {
    match text.char_indices().nth(MAX_BODY_CHARS) {
        Some((cut, _)) => (&text[..cut], true),
        None => (text, false),
    }
}

/// `limit` characters of `text` from the character `offset` on, and where the next page starts.
pub(crate) fn page_of(text: &str, offset: usize, limit: usize) -> (&str, Option<usize>) {
    let rest = text.char_indices().nth(offset).map_or("", |(at, _)| &text[at..]);
    match rest.char_indices().nth(limit) {
        Some((cut, _)) => (&rest[..cut], Some(offset + limit)),
        None => (rest, None),
    }
}

/// `None` when nothing came back.
pub(crate) fn response_json(ctx: &ToolContext, record: &MaskedSendRecord) -> Result<Option<Value>> {
    let Some(response) = record.response_view() else { return Ok(None) };
    let headers: Vec<Value> = response.headers.iter().map(|(k, v)| json!({"key": k, "value": v})).collect();
    let mut out = json!({
        "status": response.status,
        "status_text": response.status_text,
        "elapsed_ms": response.elapsed_ms,
        "size_bytes": response.size_bytes,
        "headers": headers,
        "truncated": response.truncated,
        "collection": record.collection,
        "environment": record.environment,
    });
    match record.body_for_agents() {
        Some((body, incomplete)) => {
            // As a whole, before it is cut: also the secrets this request did not know.
            let body = workspace_secrets(&ctx.workspace)?.mask(body);
            let (text, next) = page_of(&body, 0, MAX_BODY_CHARS);
            out["body"] = json!(text);
            out["truncated"] = json!(next.is_some() || incomplete);
            if let Some(next) = next {
                out["next_offset"] = json!(next);
            }
            if !body.is_empty() {
                out["response_id"] = json!(keep_response(&ctx.workspace, ctx.caller, body, incomplete));
            }
        }
        None => {
            out["body"] = Value::Null;
            out["binary"] = json!(true);
        }
    }
    if !record.unresolved.is_empty() {
        out["unresolved_variables"] = json!(record.unresolved);
    }
    if !record.tests.is_empty() {
        out["tests"] = json!(record.tests);
    }
    let captures = captures_for_agents(&record.captures);
    if !captures.is_empty() {
        out["captures"] = json!(captures);
    }
    if !record.hooks_for_agent.is_empty() {
        out["hooks"] = json!(record.hooks_for_agent);
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::page_of;

    #[test]
    fn pages_are_cut_between_characters_and_leave_nothing_out() {
        let text = "a\u{20ac}b\u{1f600}c";
        assert_eq!((page_of(text, 0, 2), page_of(text, 2, 2), page_of(text, 4, 2)), (("a\u{20ac}", Some(2)), ("b\u{1f600}", Some(4)), ("c", None)));
        assert_eq!((page_of(text, 0, 5), page_of(text, 5, 1), page_of(text, 9, 1)), ((text, None), ("", None), ("", None)));
    }
}
