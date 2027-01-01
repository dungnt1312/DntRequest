//! Where the answer of an example comes from when an agent does not write it: a row of the request log, or an example that
//! gets another name.

use crate::api_tool_registry::{ToolContext, optional_str};
use crate::project_ref::ProjectKey;
use crate::request_log_query::LogDetail;
use crate::response_examples_store::ExampleResponse;
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;

/// The arguments that say what the answer was.
const WRITTEN: [&str; 4] = ["status", "status_text", "headers", "body"];

fn ensure_only(args: &Value, source: &str, others: &[&str]) -> Result<()> {
    if let Some(given) = WRITTEN.iter().chain(others).find(|key| !args[**key].is_null()) {
        bail!("\"{source}\" cannot be given together with \"{given}\"");
    }
    Ok(())
}

/// The row `id` of the log as an agent may use it: of this project, and not sent by a hook (`request_log_for_agents`). The
/// number is not repeated: it is nobody's text yet.
pub(crate) fn row_of_project(ctx: &ToolContext, id: &Value, argument: &str) -> Result<LogDetail> {
    let id = id.as_i64().with_context(|| format!("\"{argument}\" must be the `id` of a row of query_request_log"))?;
    let log = ctx.log.as_deref().ok_or_else(|| anyhow!("request log is not enabled"))?;
    log.flush();
    let own = ProjectKey::of(ctx.real_workspace());
    let found = log.detail(id)?.filter(|detail| detail.row.project.as_ref() == Some(&own) && detail.row.parent_send_id.is_none() && detail.row.sent_by_hook.is_none());
    found.with_context(|| format!("the request log of this project has no row with the id in \"{argument}\""))
}

/// The answer that `from_log` names. It was masked before it was logged, and is masked again with the example.
pub(crate) fn logged_response(ctx: &ToolContext, args: &Value) -> Result<Option<ExampleResponse>> {
    if args["from_log"].is_null() {
        return Ok(None);
    }
    ensure_only(args, "from_log", &["rename_from"])?;
    let LogDetail { row, response_headers, response_body, .. } = row_of_project(ctx, &args["from_log"], "from_log")?;
    let status = row.status.context("this request got no answer, so there is nothing to keep")?;
    let status_text = reqwest::StatusCode::from_u16(status).ok().and_then(|status| status.canonical_reason()).unwrap_or_default().to_string();
    Ok(Some(ExampleResponse { status, status_text, headers: response_headers, body: response_body, truncated: row.body_truncated, size_bytes: row.response_bytes as usize, elapsed_ms: row.duration_ms }))
}

/// The example that gets another name.
pub(crate) fn renamed_from(args: &Value) -> Result<Option<&str>> {
    let Some(from) = optional_str(args, "rename_from")?.map(str::trim) else { return Ok(None) };
    ensure!(!from.is_empty(), "\"rename_from\" is empty");
    ensure_only(args, "rename_from", &["from_log"])?;
    Ok(Some(from))
}
