//! Read-only tools over the request log. Everything in it was masked before it was written. An agent sees the rows of the
//! project it works in and no others, those of unknown project included; no argument changes that.

use crate::api_tool_example_source::row_of_project;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema};
use crate::api_tool_send_result::capped;
use crate::app_paths::now_ms;
use crate::project_ref::ProjectKey;
use crate::request_log_filter::LogFilter;
use crate::request_log_for_agents::{captures_json, header_lists, request_body, row_json};
use crate::request_log_latency::request_latency;
use crate::request_log_query::LogDetail;
use crate::request_log_stats::{Bucket, buckets, kpis, top_failing};
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};

const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 200;
const TOP_FAILING: u32 = 10;
/// A week.
const MAX_BUCKET_MINUTES: u64 = 10_080;
const MAX_BUCKETS: u64 = 500;
pub(crate) const QUERY_LOG: &str = "query_request_log";
pub(crate) const ROW_ID: &str = "id";

fn log_of(ctx: &ToolContext) -> Result<&RequestLog> {
    let log = ctx.log.as_deref().ok_or_else(|| anyhow!("request log is not enabled"))?;
    // Includes the send that happened just before this call.
    log.flush();
    Ok(log)
}

fn filter_of(ctx: &ToolContext, args: &Value) -> Result<LogFilter> {
    let given: serde_json::Map<String, Value> =
        args.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    let filter: LogFilter = serde_json::from_value(Value::Object(given)).context("invalid filter")?;
    Ok(LogFilter { project: Some(ProjectKey::of(&ctx.workspace)), with_unassigned: false, for_agents: true, ..filter })
}

/// `out` with what is asked for of the row besides the table's columns.
fn add_detail(out: &mut Value, detail: &LogDetail, bodies: bool, headers: bool) {
    if headers {
        header_lists(detail).into_iter().for_each(|(key, list)| out[key] = list);
    }
    if !bodies {
        return;
    }
    for (key, body) in [("request_body", request_body(detail)), ("response_body", detail.response_body.as_deref())] {
        let (text, cut) = body.map_or((None, false), |b| {
            let (text, cut) = capped(b);
            (Some(text), cut)
        });
        out[key] = json!(text);
        if cut {
            out["body_truncated"] = json!(true);
        }
    }
    out["tests"] = json!(detail.tests);
    out["captures"] = captures_json(detail);
}

fn query_request_log(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let log = log_of(ctx)?;
    if !args[ROW_ID].is_null() {
        let detail = row_of_project(ctx, &args[ROW_ID], ROW_ID)?;
        let mut out = row_json(&detail.row)?;
        add_detail(&mut out, &detail, true, true);
        return Ok(json!({"rows": [out]}));
    }
    let offset = match &args["offset"] {
        Value::Null => 0,
        value => value.as_u64().and_then(|offset| u32::try_from(offset).ok()).ok_or_else(|| anyhow!("\"offset\" must be a non-negative integer"))?,
    };
    let limit = match &args["limit"] {
        Value::Null => DEFAULT_LIMIT,
        value => value.as_u64().ok_or_else(|| anyhow!("\"limit\" must be a positive integer"))?.min(MAX_LIMIT),
    };
    let include = |key: &str| args[key].as_bool().unwrap_or(false);
    let (bodies, headers) = (include("include_bodies"), include("include_headers"));
    let mut rows = Vec::new();
    for row in log.query(&filter_of(ctx, args)?, limit as u32, offset)? {
        let mut out = row_json(&row)?;
        if (bodies || headers) && let Some(detail) = log.detail(row.id)? {
            add_detail(&mut out, &detail, bodies, headers);
        }
        rows.push(out);
    }
    Ok(json!({"rows": rows}))
}

fn request_stats(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let log = log_of(ctx)?;
    let filter = filter_of(ctx, args)?;
    let mut out = json!({"now_ms": now_ms(), "kpis": kpis(log, &filter)?, "top_failing": top_failing(log, &filter, TOP_FAILING)?, "slowest": request_latency(log, &filter, TOP_FAILING)?});
    if !args["bucket_minutes"].is_null() {
        out["over_time"] = json!(over_time(log, &filter, &args["bucket_minutes"])?);
    }
    Ok(out)
}

/// Requests of each caller per bucket.
fn over_time(log: &RequestLog, filter: &LogFilter, minutes: &Value) -> Result<Vec<Bucket>> {
    let minutes = minutes.as_u64().filter(|minutes| (1..=MAX_BUCKET_MINUTES).contains(minutes)).ok_or_else(|| anyhow!("\"bucket_minutes\" must be a whole number from 1 to {MAX_BUCKET_MINUTES}"))?;
    let width = minutes * 60_000;
    let too_many = || anyhow!("these are more than {MAX_BUCKETS} time buckets; give a larger \"bucket_minutes\" or a shorter range");
    // Before they are made: a range that is given is filled up with empty ones.
    if let (Some(from), Some(to)) = (filter.from_ms, filter.to_ms)
        && to.saturating_sub(from) / width >= MAX_BUCKETS
    {
        return Err(too_many());
    }
    let found = buckets(log, filter, width)?;
    if found.len() as u64 > MAX_BUCKETS + 1 { Err(too_many()) } else { Ok(found) }
}

fn range_properties() -> Value {
    json!({
        "from_ms": {"type": "integer", "description": "Unix time in ms, inclusive"},
        "to_ms": {"type": "integer", "description": "Unix time in ms, inclusive"},
        "collection": {"type": "string"},
        "item_path": {"type": "string", "description": "Saved request, `collection/folder/name`"}
    })
}

pub(crate) fn tools() -> Vec<FnTool> {
    vec![
        FnTool {
            name: QUERY_LOG,
            description: "List logged requests of every caller, newest first: time, caller, request, status, outcome, duration. With `id` one of them in full. Of a request with hooks its method, address, headers and body are not shown (nor found with `method`), and requests that hooks sent are left out. Secret values appear as `{{name}}`.",
            parameters: || {
                let mut properties = range_properties();
                properties["callers"] = json!({"type": "array", "items": {"type": "string", "enum": ["user", "chat", "mcp", "schedule"]}});
                properties["outcomes"] =
                    json!({"type": "array", "items": {"type": "string", "enum": ["ok", "http_error", "network_error", "blocked", "denied", "cancelled"]}});
                properties["status_class"] = json!({"type": "integer", "description": "2, 3, 4 or 5"});
                properties["method"] = json!({"type": "string"});
                properties["text"] = json!({"type": "string", "description": "Found in the URL or the request path"});
                properties["run_id"] = json!({"type": "string", "description": "Only the requests of this collection run (see run_collection)"});
                properties["limit"] = json!({"type": "integer", "description": "Default 50, at most 200"});
                properties[ROW_ID] = json!({"type": "integer", "description": "`id` of one row: it comes with its headers and bodies, and the other arguments do not count"});
                properties["offset"] = json!({"type": "integer", "description": "Rows to skip, for the next page; default 0"});
                properties["include_headers"] = json!({"type": "boolean", "description": "Add request and response headers; credentials are left out"});
                properties["include_bodies"] = json!({"type": "boolean", "description": "Add request and response bodies (at most 20000 characters each), assertion and capture results"});
                object_schema(properties, &[])
            },
            label: |_| "Read the request log".into(),
            run: query_request_log,
        },
        FnTool {
            name: "request_stats",
            description: "Request counts, error rate, average / p50 / p95 / p99 duration, the most failing and the slowest requests over a time range. Requests the user cancelled count in \"requests\" and \"cancelled\" only.",
            parameters: || {
                let mut properties = range_properties();
                properties["bucket_minutes"] = json!({"type": "integer", "description": "Also count the requests per time bucket of this width, as `over_time` (by caller, oldest first, at most 500; empty buckets only when `from_ms` and `to_ms` are given)"});
                object_schema(properties, &[])
            },
            label: |_| "Compute request statistics".into(),
            run: request_stats,
        },
    ]
}
