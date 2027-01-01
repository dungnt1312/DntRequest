//! `save_scheduled_check` and `list_scheduled_checks`: an agent proposes a check of a request or folder, and reads what
//! came of the checks there are. A check sends by itself, so it waits until the user approves it in the app,
//! unless their setting "Agent approvals" lets it start (`schedule_approvals`); nothing here can approve one, and any change makes it wait again.

use crate::agent_environment_choice::environment_of_call;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, path_arg, shown};
use crate::caller_policy::{Access, Caller};
use crate::chat_change::{Change, apply_together, read_rel};
use crate::collection_environment_store::{CollectionEnvironments, ENVIRONMENT_NOT_FOUND};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::project_ref::ProjectKey;
use crate::request_log_filter::LogFilter;
use crate::request_log_query::LogRow;
use crate::request_log_store::RequestLog;
use crate::schedule_approvals::approval_needed;
use crate::schedule_job::JobId;
use crate::scheduled_check_store::{ScheduledCheck, checks_rel, list_checks, text_with_check};
use crate::staged_environments::is_only_staged;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

pub(crate) const SAVE_CHECK: &str = "save_scheduled_check";
pub(crate) const LIST_CHECKS: &str = "list_scheduled_checks";

const MAX_MINUTES: u64 = 10_080;
/// Scheduled sends looked at for the last one of a check.
const MAX_ROWS: u32 = 200;

fn number(args: &Value, key: &str, range: std::ops::RangeInclusive<u64>) -> Result<Option<u64>> {
    match &args[key] {
        Value::Null => Ok(None),
        value => value.as_u64().filter(|n| range.contains(n)).map(Some).ok_or_else(|| anyhow!("\"{key}\" must be a whole number from {} to {}", range.start(), range.end())),
    }
}

/// The environment as listed, when it lets the calling agent and a schedule send.
fn checked_environment(ctx: &ToolContext, definitions: &Workspace, collection: &str, named: Option<&str>) -> Result<Option<String>> {
    let Some(name) = environment_of_call(ctx, collection, named)? else { return Ok(None) };
    let (ws, staged) = (&ctx.workspace, &ctx.agent.staged);
    let environment = if is_only_staged(ws, Some(definitions), Some(collection)) {
        staged.load_only_staged(ws, collection, &name)?
    } else {
        let stored = CollectionEnvironments::open(ws, collection)?.list()?;
        ensure!(staged.names(collection, stored).iter().any(|known| same_name(known, &name)), "{ENVIRONMENT_NOT_FOUND}: {name}");
        staged.load(ws, collection, &name)?
    };
    for caller in [ctx.caller, Caller::Schedule] {
        let who = if caller == Caller::Schedule { "schedules".to_string() } else { caller.to_string() };
        ensure!(environment.policy.access(caller, environment.production) != Access::Deny, "the policy of environment {name} does not let {who} send requests, so there can be no scheduled check with it; only the user can change that, in the app");
    }
    Ok(Some(environment.name))
}

/// `definitions`: where the requests are, which in review mode is the review copy.
pub(crate) fn planned_check(ctx: &ToolContext, definitions: &Workspace, args: &Value) -> Result<(ScheduledCheck, Change)> {
    let path = path_arg(args, "path")?;
    let folder = definitions.root().join(path.as_str()).is_dir();
    ensure!(folder || definitions.exists(&path), "request or folder not found: {path}");
    ensure!(!definitions.is_websocket(&path), "{path} is a WebSocket; only the user can open one, so it cannot be checked");
    let expect_status = number(args, "expect_status", 100..=599)?;
    if folder {
        ensure!(expect_status.is_none(), "{path} is a folder: its check expects that every request passes its own assertions, so it has no \"expect_status\"");
        ensure!(!definitions.request_paths_in(&path)?.is_empty(), "there is no request to run in {path}");
    } else {
        definitions.read_request(&path)?;
    }
    let every_minutes = number(args, "every_minutes", 1..=MAX_MINUTES)?.context("missing argument \"every_minutes\"")?;
    let environment = if path.parent().is_none() && !folder { None } else { checked_environment(ctx, definitions, path.collection(), optional_str(args, "environment")?)? };
    let check = ScheduledCheck { request: path.to_string(), folder, environment, every_minutes: every_minutes as u32, expect_status: expect_status.unwrap_or(200) as u16 };
    let rel = checks_rel(path.collection());
    let change = Change::File { before: read_rel(definitions, &rel), after: Some(text_with_check(definitions, check.clone())?), rel };
    Ok((check, change))
}

fn check_json(check: &ScheduledCheck) -> Value {
    let mut out = json!({"path": check.request, "folder": check.folder, "environment": check.environment, "every_minutes": check.every_minutes});
    if !check.folder {
        out["expect_status"] = json!(check.expect_status);
    }
    out
}

/// What the agent hears. `ws`: the workspace itself, where the approvals are.
pub(crate) fn check_saved(ws: &Workspace, check: &ScheduledCheck, written: bool) -> Value {
    let waits = !written || approval_needed(ws, &JobId::Check(check.request.clone())).is_some();
    let mut out = json!({"saved": true, "check": check_json(check), "needs_approval": waits});
    if waits {
        out["note"] = json!("paused: it starts after the user approves it in the Monitor or under Approvals. Only the user can. Tell the user.");
    }
    out
}

pub(crate) fn save_scheduled_check(ctx: &ToolContext, args: &Value) -> Result<(Value, Vec<Change>)> {
    let (check, change) = planned_check(ctx, &ctx.workspace, args)?;
    let mut changes = vec![change];
    apply_together(&mut changes, &ctx.workspace)?;
    Ok((check_saved(&ctx.workspace, &check, true), changes))
}

/// The newest scheduled send of the request with this environment, or the newest run of the folder.
fn last_result(ws: &Workspace, log: &RequestLog, check: &ScheduledCheck) -> Result<Value> {
    let path = ItemPath::parse(&check.request)?;
    let filter = LogFilter { project: Some(ProjectKey::of(ws)), for_agents: true, callers: vec!["schedule".into()], ..Default::default() };
    let same_environment = |row: &LogRow| same_name(row.environment.as_deref().unwrap_or_default(), check.environment.as_deref().unwrap_or_default());
    let passed = |row: &LogRow| row.outcome == "ok" && row.tests_failed == 0;
    if !check.folder {
        let rows = log.query(&LogFilter { item_path: Some(path.to_string()), ..filter }, MAX_ROWS, 0)?;
        let found = rows.iter().find(|row| same_environment(row));
        return Ok(found.map_or(Value::Null, |row| {
            let as_expected = row.status == Some(check.expect_status) && row.tests_failed == 0;
            json!({"at_ms": row.at_ms, "status": row.status, "outcome": row.outcome, "passed": as_expected, "duration_ms": row.duration_ms})
        }));
    }
    let inside = format!("{path}/");
    let rows = log.query(&LogFilter { collection: Some(path.collection().to_string()), ..filter.clone() }, MAX_ROWS, 0)?;
    let is_inside = |row: &LogRow| row.item_path.as_deref().is_some_and(|item| item.get(..inside.len()).is_some_and(|start| same_name(start, &inside)));
    let Some(run) = rows.iter().find(|row| row.run_id.is_some() && same_environment(row) && is_inside(row)).and_then(|row| row.run_id.clone()) else { return Ok(Value::Null) };
    let rows = log.query(&LogFilter { run_id: Some(run.clone()), ..filter }, MAX_ROWS, 0)?;
    let failed = rows.iter().filter(|row| !passed(row)).count();
    Ok(json!({"at_ms": rows.iter().map(|row| row.at_ms).min(), "run_id": run, "requests": rows.len(), "failed": failed, "passed": failed == 0}))
}

/// `definitions` as in `planned_check`; whether a check is approved is known in the workspace itself only.
pub(crate) fn list_with_definitions(ctx: &ToolContext, definitions: &Workspace, args: &Value) -> Result<Value> {
    let wanted = optional_str(args, "collection")?.map(str::trim).filter(|name| !name.is_empty());
    let log = ctx.log.as_deref();
    log.into_iter().for_each(RequestLog::flush);
    let stored = list_checks(&ctx.workspace)?;
    let in_collection = |check: &ScheduledCheck| wanted.is_none_or(|wanted| ItemPath::parse(&check.request).is_ok_and(|path| same_name(path.collection(), wanted)));
    let checks = list_checks(definitions)?.into_iter().filter(in_collection).map(|check| {
        let mut out = check_json(&check);
        let waits = if stored.contains(&check) { approval_needed(&ctx.workspace, &JobId::Check(check.request.clone())) } else { Some("not applied yet: it waits for the user's review".to_string()) };
        out["state"] = json!(if waits.is_some() { "waiting_for_approval" } else { "approved" });
        if let Some(why) = waits {
            out["waits_because"] = json!(why);
        }
        out["last_scheduled_result"] = log.map_or(Ok(Value::Null), |log| last_result(&ctx.workspace, log, &check))?;
        anyhow::Ok(out)
    });
    Ok(json!({"checks": checks.collect::<Result<Vec<_>>>()?, "now_ms": crate::app_paths::now_ms()}))
}

pub(crate) fn tools() -> [FnTool; 2] {
    [
        FnTool {
            name: LIST_CHECKS,
            description: "List the scheduled checks (a saved request or folder that is sent every few minutes while the app is open): what each expects, whether it is approved, by the user or by their settings, or waits (`state`, `waits_because`), and the last scheduled result in the request log.",
            parameters: || object_schema(json!({"collection": {"type": "string", "description": "Only this collection"}}), &[]),
            label: |_| "List scheduled checks".into(),
            run: |ctx, args| list_with_definitions(ctx, &ctx.workspace, args),
        },
        FnTool {
            name: SAVE_CHECK,
            description: "Create a scheduled check of a saved request or folder, or replace the one it has: it is sent every `every_minutes` while the app is open. A request is expected to answer with `expect_status`, a folder to pass all its assertions. It may stay paused until the user approves it in the app, again after every change; `needs_approval` in the result says so, and you cannot approve it. Refused when the environment's policy does not let schedules (or you) send. Delete one with delete_entry.",
            parameters: || {
                object_schema(
                    json!({
                        "path": {"type": "string", "description": "Saved request or folder, `collection/folder/name`"},
                        "every_minutes": {"type": "integer", "minimum": 1, "maximum": MAX_MINUTES},
                        "expect_status": {"type": "integer", "minimum": 100, "maximum": 599, "description": "Of a request only; default 200"},
                        "environment": {"type": "string", "description": "Name; default is the one selected in the app, else the collection's default"}
                    }),
                    &["path", "every_minutes"],
                )
            },
            label: |args| format!("Schedule a check of {}", shown(args, "path")),
            run: |ctx, args| Ok(save_scheduled_check(ctx, args)?.0),
        },
    ]
}
