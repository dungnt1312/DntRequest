//! `read_response_body`: the rest of an answer that `send_request` had to cut, or the part of it a JSONPath picks. It
//! reads what `agent_response_store` keeps. The whole text is masked once more before a page is cut out of it, with
//! the secrets as they are now, so that a secret at the border of two pages does not come out in two halves.

use crate::agent_response_store::{KEPT_RESPONSES, find_response};
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, required_str, shown};
use crate::api_tool_send_result::{MAX_BODY_CHARS, page_of};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::json_path_filter::parse;
use crate::masked_json_text::parse_masked_json;
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

pub(crate) const READ_RESPONSE_BODY: &str = "read_response_body";

fn number(args: &Value, key: &str) -> Result<Option<usize>> {
    match &args[key] {
        Value::Null => Ok(None),
        value => value.as_u64().and_then(|n| usize::try_from(n).ok()).map(Some).ok_or_else(|| anyhow!("\"{key}\" must be a whole number, 0 or more")),
    }
}

/// What `path` picks out of `text`: the value itself, or a list when there are several.
fn picked(text: &str, path: &str, incomplete: bool) -> Result<(String, usize)> {
    let path = parse(path)?;
    let json = parse_masked_json(text).with_context(|| if incomplete { "only the start of this answer is kept, which cannot be searched with json_path; read it with offset" } else { "json_path needs a JSON body; read it with offset" })?;
    let found = path.select(&json);
    let text = match &found[..] {
        [] => return Err(anyhow!("nothing in the body matches json_path")),
        [one] => one.to_string(),
        many => json!(many).to_string(),
    };
    Ok((text, found.len()))
}

fn read_response_body(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let (id, offset) = (required_str(args, "response_id")?, number(args, "offset")?.unwrap_or(0));
    let limit = number(args, "limit")?.unwrap_or(MAX_BODY_CHARS);
    ensure!(limit > 0, "\"limit\" must be at least 1");
    let kept = find_response(&ctx.workspace, ctx.caller, id).ok_or_else(|| anyhow!("there is no such response: only those of your last {KEPT_RESPONSES} sends in this project are kept, until the app is closed. Send the request again"))?;
    let secrets = workspace_secrets(&ctx.workspace)?;
    let mut text = secrets.mask(&kept.body);
    let mut out = json!({"response_id": id, "offset": offset});
    if let Some(path) = optional_str(args, "json_path")? {
        let (part, matches) = picked(&text, path, kept.incomplete)?;
        (text, out["matches"]) = (secrets.mask(&part), json!(matches));
    } else if kept.incomplete {
        out["incomplete"] = json!("the answer was longer than what is kept of it");
    }
    let total = text.chars().count();
    ensure!(offset <= total, "\"offset\" is behind the end: there are {total} characters");
    let (page, next) = page_of(&text, offset, limit.min(MAX_BODY_CHARS));
    (out["body"], out["total_chars"]) = (json!(page), json!(total));
    if let Some(next) = next {
        out["next_offset"] = json!(next);
    }
    Ok(out)
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: READ_RESPONSE_BODY,
        description: "Read more of the body of an answer to one of your own send_request calls (the last 20 per project). Without `json_path`: the text from `offset` on; go on with `next_offset` until it is missing. With `json_path`: only the matching part of a JSON body as JSON (a list when several match), which is cheaper than reading all of it. Secret values appear as `{{name}}`; a withheld answer stays withheld.",
        parameters: || {
            object_schema(
                json!({
                    "response_id": {"type": "string", "description": "From the result of send_request"},
                    "offset": {"type": "integer", "minimum": 0, "description": "Characters to skip, default 0; use `next_offset` of the answer before"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_BODY_CHARS, "description": "Characters to return, default and at most 20000"},
                    "json_path": {"type": "string", "description": "For example $.data[*].id; supports keys, indexes, slices, [*] and .."}
                }),
                &["response_id"],
            )
        },
        label: |args| format!("Read the body of {}", shown(args, "response_id")),
        run: read_response_body,
    }
}
