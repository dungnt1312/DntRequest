//! `run_collection` and `read_run_report`: a whole folder run by an agent, through the same gateway as
//! a single send. Both answer with the masked report.

use crate::agent_environment_choice::environment_of_call;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, path_arg, shown};
use crate::collection_runner::{RunOptions, plan_run, run_collection};
use crate::run_report::{RunReport, RunSummary, load_report, recent_reports, save_report};
use crate::run_report_for_agents::{NOTE, report_for_agents};
use crate::send_gateway::SendContext;
use crate::staged_environments::is_only_staged;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

const MAX_AGENT_SENDS: usize = 500;
const MAX_AGENT_DELAY_MS: u64 = 10_000;
/// More results than this are cut, failures first.
const MAX_RESULTS: usize = 100;

fn number(args: &Value, key: &str, default: u64, max: u64) -> Result<u64> {
    match &args[key] {
        Value::Null => Ok(default),
        value => value.as_u64().filter(|n| *n <= max).ok_or_else(|| anyhow!("\"{key}\" must be a whole number, at most {max}")),
    }
}

fn flag(args: &Value, key: &str) -> Result<bool> {
    match &args[key] {
        Value::Null => Ok(false),
        value => value.as_bool().ok_or_else(|| anyhow!("\"{key}\" must be true or false")),
    }
}

fn summary_json(summary: RunSummary) -> Value {
    let mut out = json!(summary);
    // Zero would be a lie (`NOTE`).
    out["needs_the_user"].as_object_mut().and_then(|needs| needs.remove("hook_writes"));
    out
}

fn report_json(stored: &RunReport) -> Result<Value> {
    let report = &report_for_agents(stored);
    let mut results: Vec<_> = report.results.iter().collect();
    let cut = results.len() > MAX_RESULTS;
    if cut {
        // Stable: each group stays in order.
        results.sort_by_key(|r| !r.outcome.is_failure());
        results.truncate(MAX_RESULTS);
    }
    let mut out = serde_json::to_value(report)?;
    (out["success"], out["summary"], out["results"]) = (json!(report.is_success()), summary_json(report.summary()), json!(results));
    if stored.results.iter().any(|result| result.hooks > 0) {
        out["hooks"] = json!(NOTE);
    }
    if cut {
        out["note"] = json!(format!("only {MAX_RESULTS} of {} results are listed, failures first; query_request_log with run_id lists the sends", report.results.len()));
    }
    Ok(out)
}

fn run(ctx: &ToolContext, args: &Value) -> Result<Value> {
    run_with_definitions(ctx, &ctx.workspace, args)
}

/// Runs requests and folder settings read from `definitions` (the chat's review copy); secrets,
/// policy, log and report belong to the real workspace.
pub(crate) fn run_with_definitions(ctx: &ToolContext, definitions: &Workspace, args: &Value) -> Result<Value> {
    let target = path_arg(args, "path")?;
    ensure!(!is_only_staged(&ctx.workspace, Some(definitions), Some(target.collection())), "collection {} is staged and not applied yet, so it cannot be run as a whole: send its requests one at a time, or ask the user to apply it", target.collection());
    let plan = plan_run(definitions, &target)?;
    let environment = environment_of_call(ctx, target.collection(), optional_str(args, "environment")?)?;
    let only = match &args["requests"] {
        Value::Null => None,
        list => {
            let paths: Vec<String> = serde_json::from_value(list.clone()).context("\"requests\" must be a list of request paths")?;
            if let Some(unknown) = paths.iter().find(|p| !plan.iter().any(|planned| planned.path.as_str() == p.as_str())) {
                return Err(anyhow!("{unknown} is not a request of {target}"));
            }
            Some(paths.into_iter().collect())
        }
    };
    let options = RunOptions {
        environment,
        iterations: number(args, "iterations", 1, MAX_AGENT_SENDS as u64)? as u32,
        delay_ms: number(args, "delay_ms", 0, MAX_AGENT_DELAY_MS)?,
        stop_on_failure: flag(args, "stop_on_failure")?,
        use_environment_cookies: flag(args, "use_environment_cookies")?,
        only,
        ..Default::default()
    };
    let sends = plan.iter().filter(|planned| options.selects(planned)).count() * options.iterations as usize;
    ensure!(sends <= MAX_AGENT_SENDS, "this run would send {sends} requests; at most {MAX_AGENT_SENDS} are allowed for an agent");
    let mut context = SendContext::of_tool(ctx);
    context.definitions = Some(definitions.clone());
    let report = run_collection(&context, &target, &plan, &options, ctx.caller, |_| {})?;
    let mut out = report_json(&report)?;
    if let Err(error) = save_report(&ctx.workspace, &report) {
        out["warning"] = json!(format!("{error:#}"));
    }
    Ok(out)
}

fn read_report(ctx: &ToolContext, args: &Value) -> Result<Value> {
    match optional_str(args, "id")?.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => report_json(&load_report(&ctx.workspace, id)?),
        None => {
            let runs: Vec<Value> = recent_reports(&ctx.workspace, 20)
                .iter()
                .map(report_for_agents)
                .map(|r| json!({"id": r.id, "target": r.target, "environment": r.environment, "caller": r.caller, "started_ms": r.started_ms, "success": r.is_success(), "summary": summary_json(r.summary())}))
                .collect();
            Ok(json!({"runs": runs}))
        }
    }
}

pub(crate) fn tools() -> Vec<FnTool> {
    vec![
        FnTool {
            name: "run_collection",
            description: "Run every request of a folder or collection in tree order, with captures passed on to later requests, and return a report: per request its outcome, status, assertion results and error. Without assertions a status below 400 passes. A `note` marks a request whose capture was not stored because the user has not confirmed it; `success` is false then. A request whose hook waits for the user's review is not sent and the run goes on (`needs_the_user`); tell the user. The user may be asked once for the whole run. Secret values appear as `{{name}}`.",
            parameters: || {
                object_schema(
                    json!({
                        "path": {"type": "string", "description": "Folder or collection, `collection/folder`"},
                        "environment": {"type": "string", "description": "Environment of that collection; default is the one selected in the app, else the collection's default"},
                        "requests": {"type": "array", "items": {"type": "string"}, "description": "Only these request paths, also ones marked to be skipped in runs"},
                        "iterations": {"type": "integer", "description": "Default 1; at most 500 requests in total"},
                        "delay_ms": {"type": "integer", "description": "Pause between requests, at most 10000"},
                        "stop_on_failure": {"type": "boolean"},
                        "use_environment_cookies": {"type": "boolean", "description": "Default false: the run works on a copy of the cookies"}
                    }),
                    &["path"],
                )
            },
            label: |args| format!("Run {}", shown(args, "path")),
            run,
        },
        FnTool {
            name: "read_run_report",
            description: "Read the report of a collection run by its id, or without an id list the newest runs of every caller.",
            parameters: || object_schema(json!({"id": {"type": "string", "description": "`run-...`, as returned by run_collection"}}), &[]),
            label: |args| args["id"].as_str().map_or_else(|| "List collection runs".into(), |id| format!("Read run report {id}")),
            run: read_report,
        },
    ]
}
