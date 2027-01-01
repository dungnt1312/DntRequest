//! Tools over dashboard panels, so an agent can build a dashboard from a described API. A panel
//! makes the app send a request on a schedule, so one made here may stay paused until the user
//! approves it in the Monitor (`schedule_approvals`); the environment's policy is checked as well.
//! A value panel sends nothing, but it reads the user's own answers, so it collects nothing until the user
//! confirms it (`value_panel_approvals`). It gives numbers only, never one that is a secret
//! (`response_value_reading`), and only of environments the agent may send with.

use crate::api_tool_item_guard::ensure_item_path;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, required_str, shown};
use crate::caller_policy::{Access, Caller};
use crate::collection_environment_store::CollectionEnvironments;
use crate::dashboard_panel_extract::ExtractRule;
use crate::dashboard_panel_store::{ChartKind, Panel, PanelRef, list_panels, load_panel, save_panel};
use crate::dashboard_panel_rename::planned_rename;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::project_ref::ProjectKey;
use crate::request_log_store::RequestLog;
use crate::response_value_rule::ValueRule;
use crate::response_value_series::{panel_series, step_of};
use crate::schedule_approvals::approval_needed;
use crate::schedule_job::JobId;
use crate::value_panel_approvals::panel_waits;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

/// Points returned by `read_panel_data`.
const DEFAULT_POINTS: u64 = 100;
const MAX_POINTS: u64 = 1000;
const HOUR_MS: u64 = 3_600_000;

pub(crate) fn panel_arg(args: &Value) -> Result<PanelRef> {
    PanelRef::new(required_str(args, "collection")?, required_str(args, "name")?)
}

/// `real`: where the approvals are; `panel` may be one that is only proposed.
fn needs_approval(real: &Workspace, id: &PanelRef, panel: &Panel) -> bool {
    panel.refresh_minutes.is_some() && (load_panel(real, id).ok().as_ref() != Some(panel) || approval_needed(real, &JobId::Panel(id.clone())).is_some())
}

/// What cannot be read has no yes.
fn needs_confirmation(real: &Workspace, id: &PanelRef, panel: &Panel) -> bool {
    panel_waits(real, id, panel).unwrap_or(true)
}

/// The user has to say yes to the panel before it works.
pub(crate) fn waits_for_user(real: &Workspace, id: &PanelRef, panel: &Panel) -> bool {
    needs_approval(real, id, panel) || needs_confirmation(real, id, panel)
}

fn add_waiting(out: &mut Value, real: &Workspace, id: &PanelRef, panel: &Panel) {
    out["needs_approval"] = json!(needs_approval(real, id, panel));
    if panel.response_value.is_some() {
        out["needs_confirmation"] = json!(needs_confirmation(real, id, panel));
    }
}

fn panel_json(id: &PanelRef, panel: &Panel) -> Value {
    let mut out = json!(panel);
    out["collection"] = json!(id.collection);
    out["name"] = json!(id.name);
    out
}

fn list_dashboard_panels(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let wanted = optional_str(args, "collection")?;
    let panels: Vec<Value> = list_panels(&ctx.workspace)?
        .into_iter()
        .filter(|(id, _)| wanted.is_none_or(|c| same_name(c, &id.collection)))
        .map(|(id, panel)| match panel {
            Ok(panel) => {
                let mut out = panel_json(&id, &panel);
                add_waiting(&mut out, ctx.real_workspace(), &id, &panel);
                out
            }
            Err(error) => json!({"collection": id.collection, "name": id.name, "error": error}),
        })
        .collect();
    Ok(json!({"panels": panels}))
}

/// Refuses a panel whose sends the environment does not allow to the calling agent, or to a
/// schedule when it refreshes by itself. Asks nobody: the panel waits for the user's approval.
pub(crate) fn ensure_may_schedule(ctx: &ToolContext, args: &Value) -> Result<()> {
    let value_panel = !args["response_value"].is_null();
    let Some(name) = environment_arg(args)? else {
        if value_panel {
            return ensure_may_read_all(ctx, required_str(args, "collection")?);
        }
        return Ok(());
    };
    let env = CollectionEnvironments::open(&ctx.workspace, required_str(args, "collection")?)?.load(&name)?;
    let may = |caller| env.policy.access(caller, env.production) != Access::Deny;
    ensure!(may(ctx.caller), "the policy of environment {name} does not let {} send requests, so it can't make a panel that does", ctx.caller);
    ensure!(args["refresh_minutes"].is_null() || may(Caller::Schedule), "the policy of environment {name} does not let schedules send requests; only the user can change it, in the app. Leave out \"refresh_minutes\" for a panel the user refreshes by hand");
    Ok(())
}

/// Without an environment a value panel reads the answers of all of them.
fn ensure_may_read_all(ctx: &ToolContext, collection: &str) -> Result<()> {
    let environments = CollectionEnvironments::open(&ctx.workspace, collection)?;
    for name in environments.list()? {
        let env = environments.load(&name)?;
        ensure!(env.policy.access(ctx.caller, env.production) != Access::Deny, "the policy of environment {name} does not let {} send requests, so it can't make a panel that reads its responses; name another \"environment\"", ctx.caller);
    }
    Ok(())
}

fn environment_arg(args: &Value) -> Result<Option<String>> {
    Ok(optional_str(args, "environment")?.map(str::trim).filter(|e| !e.is_empty()).map(String::from))
}

/// Unknown keys are refused: a misspelt or made-up one must not look as if it worked.
fn value_rule_arg(args: &Value) -> Result<Option<ValueRule>> {
    let given = &args["response_value"];
    if given.is_null() {
        return Ok(None);
    }
    let known = ["source", "path", "aggregate", "bucket_minutes", "unit"];
    let keys = given.as_object().context("\"response_value\" must be an object")?.keys();
    if let Some(unknown) = keys.into_iter().find(|key| !known.contains(&key.as_str())) {
        anyhow::bail!("unknown key \"{unknown}\" in \"response_value\"; known are {}", known.join(", "));
    }
    let given: serde_json::Map<String, Value> = given.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    Ok(Some(serde_json::from_value(Value::Object(given)).context("invalid \"response_value\"")?))
}

/// The panel `save_dashboard_panel` writes.
pub(crate) fn planned_panel(ctx: &ToolContext, args: &Value) -> Result<(PanelRef, Panel)> {
    let id = PanelRef::new(required_str(args, "collection")?, required_str(args, "name")?)?;
    let path = ItemPath::parse(required_str(args, "request")?)?;
    ensure_item_path(&path)?;
    let refresh_minutes = match &args["refresh_minutes"] {
        Value::Null => None,
        value => Some(value.as_u64().filter(|m| (1..=10_080).contains(m)).ok_or_else(|| anyhow!("\"refresh_minutes\" must be a whole number from 1 to 10080, or left out for manual"))? as u32),
    };
    let response_value = value_rule_arg(args)?;
    let chart = match &args["chart"] {
        Value::Null if response_value.is_some() => ChartKind::Line,
        Value::Null => ChartKind::default(),
        value => serde_json::from_value(value.clone()).context("\"chart\" must be stat, line, bar or table")?,
    };
    ensure!(response_value.is_some() != args["extract"].is_object(), "give either \"extract\" (a panel that sends the request itself) or \"response_value\" (one that reads the responses of all sends)");
    let rule = if response_value.is_some() { ExtractRule::default() } else { serde_json::from_value(args["extract"].clone()).context("invalid \"extract\"")? };
    let environment = environment_arg(args)?;
    let panel = Panel {
        title: optional_str(args, "title")?.unwrap_or(&id.name).to_string(),
        request: path.as_str().to_string(),
        environment,
        refresh_minutes,
        rule,
        chart,
        response_value,
    };
    let has = |v: &Option<String>| v.as_deref().is_some_and(|t| !t.trim().is_empty());
    let series = has(&panel.rule.items) && has(&panel.rule.x) && has(&panel.rule.y);
    ensure!(panel.response_value.is_some() || series != has(&panel.rule.value), "\"extract\" needs either `value`, or all of `items`, `x` and `y`");
    ctx.workspace.read_request(&path)?;
    ensure_may_schedule(ctx, args)?;
    Ok((id, panel))
}

fn save_dashboard_panel(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let real = ctx.real_workspace();
    let mut out = json!({"saved": true});
    let (id, panel) = if let Some(rename) = planned_rename(ctx, args)? {
        out["renamed_from"] = json!(rename.from.name);
        // The yes goes along with the name, so before the rename it is found under the old one.
        let kept = if rename.after.is_none() { Some(load_panel(&ctx.workspace, &rename.from)?) } else { None };
        if let Some(panel) = &kept {
            add_waiting(&mut out, real, &rename.from, panel);
        }
        rename.apply(&ctx.workspace)?;
        let panel = rename.panel(&ctx.workspace)?;
        if kept.is_none() {
            add_waiting(&mut out, real, &rename.to, &panel);
        }
        (rename.to, panel)
    } else {
        let (id, panel) = planned_panel(ctx, args)?;
        save_panel(&ctx.workspace, &id, &panel)?;
        add_waiting(&mut out, real, &id, &panel);
        (id, panel)
    };
    out["panel"] = panel_json(&id, &panel);
    if out["needs_confirmation"] == true {
        out["note"] = json!("waiting: it collects nothing until the user confirms it in the dashboard or under Approvals. Tell the user.");
    }
    if out["needs_approval"] == true {
        out["note"] = json!("paused: it starts refreshing after the user approves it in the Monitor. Tell the user.");
    }
    Ok(out)
}

fn read_panel_data(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let log = ctx.log.as_deref().ok_or_else(|| anyhow!("request log is not enabled"))?;
    let id = PanelRef::new(required_str(args, "collection")?, required_str(args, "name")?)?;
    let panel = load_panel(&ctx.workspace, &id)?;
    let limit = args["limit"].as_u64().unwrap_or(DEFAULT_POINTS).clamp(1, MAX_POINTS) as u32;
    log.flush();
    if let Some(rule) = &panel.response_value {
        return value_panel_data(ctx, log, &id, &panel, rule, limit.into());
    }
    let points: Vec<Value> = log.recent_samples(&ProjectKey::of(&ctx.workspace), &id.key(), limit)?.into_iter().map(|(at_ms, x, y)| json!({"at_ms": at_ms, "x": x, "y": y})).collect();
    Ok(json!({"panel": panel_json(&id, &panel), "points": points, "now_ms": crate::app_paths::now_ms()}))
}

/// The newest `limit` buckets, one per hour unless the panel says otherwise.
fn value_panel_data(ctx: &ToolContext, log: &RequestLog, id: &PanelRef, panel: &Panel, rule: &ValueRule, limit: u64) -> Result<Value> {
    let (now, step) = (crate::app_paths::now_ms(), step_of(rule, HOUR_MS));
    let from = (now / step).saturating_sub(limit - 1) * step;
    let series = panel_series(&ctx.workspace, log, id, panel, (from, now), HOUR_MS)?;
    let points: Vec<Value> = series.points.iter().map(|p| json!({"at_ms": p.at_ms, "x": "", "y": p.y})).collect();
    let mut out = json!({
        "panel": panel_json(id, panel),
        "points": points,
        "bucket_minutes": step / 60_000,
        "from_ms": from,
        "responses": series.responses,
        "without_value": series.missing,
        "hidden": series.hidden,
        "collecting_since_ms": series.since_ms,
        "now_ms": now,
    });
    if series.waiting {
        out["waiting_for_confirmation"] = json!(true);
    }
    Ok(out)
}

fn panel_properties() -> Value {
    json!({
        "collection": {"type": "string"},
        "name": {"type": "string", "description": "File name of the panel, without /"}
    })
}

pub(crate) fn tools() -> Vec<FnTool> {
    vec![
        FnTool {
            name: "list_dashboard_panels",
            description: "List the dashboard panels: saved request, environment, refresh interval, extract rule and chart kind. `needs_approval` (a panel with a refresh interval) and `needs_confirmation` (one with `response_value`): it does nothing until the user says yes in the app.",
            parameters: || object_schema(json!({"collection": {"type": "string", "description": "Only this collection"}}), &[]),
            label: |_| "List dashboard panels".into(),
            run: list_dashboard_panels,
        },
        FnTool {
            name: "save_dashboard_panel",
            description: "Create or replace a dashboard panel, of one of two kinds. With `response_value` it sends nothing: it charts one number of every logged response of the saved request, whoever sent it, from now on (numbers only; one that matches a secret is hidden; at most 20 per request); it may collect nothing until the user confirms it, again after every change of `request`, `environment`, `source` or `path`. With `extract` it sends a saved request of the collection every `refresh_minutes` while the app is open and charts values of the JSON response. A panel with `refresh_minutes` may stay paused until the user approves it in the Monitor, again after every change; the result says so. Refused when the environment's policy does not let schedules (or you) send. `rename_from` gives a panel another name: alone it keeps everything, the user's approval and the points too; with other fields the panel is replaced as usual.",
            parameters: || {
                let mut properties = panel_properties();
                properties["title"] = json!({"type": "string"});
                properties["rename_from"] = json!({"type": "string", "description": "Name of the panel that becomes `name`; nothing else is needed then"});
                properties["request"] = json!({"type": "string", "description": "Saved request of the same collection, `collection/folder/name`"});
                properties["environment"] = json!({"type": "string", "description": "Environment name of the collection; omit for none (with `response_value`: for any)"});
                properties["refresh_minutes"] = json!({"type": "integer", "description": "At least 1; omit for manual refresh only"});
                properties["chart"] = json!({"type": "string", "enum": ["stat", "line", "bar", "table"]});
                properties["extract"] = json!({
                    "type": "object",
                    "description": "Either `value` (one number), or `items` + `x` + `y` for a series, as JSONPath",
                    "properties": {
                        "value": {"type": "string"},
                        "items": {"type": "string", "description": "For example $.data[*]"},
                        "x": {"type": "string", "description": "Label inside an item, for example $.day"},
                        "y": {"type": "string", "description": "Number inside an item, for example $.orders"}
                    }
                });
                properties["response_value"] = json!({
                    "type": "object",
                    "description": "Instead of `extract` and `refresh_minutes`",
                    "properties": {
                        "source": {"type": "string", "enum": ["body", "header"], "description": "Default body"},
                        "path": {"type": "string", "description": "JSONPath to one number, for example $.data.total, or a header name"},
                        "aggregate": {"type": "string", "enum": ["last", "avg", "min", "max", "sum"], "description": "Of the values in one bucket; default last"},
                        "bucket_minutes": {"type": "integer", "description": "Omit to follow the range on screen"},
                        "unit": {"type": "string", "description": "Shown after the number, at most 16 characters"}
                    },
                    "required": ["path"]
                });
                properties["request"]["description"] = json!("Saved request of the same collection, `collection/folder/name`; needed unless a panel is only renamed");
                object_schema(properties, &["collection", "name"])
            },
            label: |args| format!("Save dashboard panel {}", shown(args, "name")),
            run: save_dashboard_panel,
        },
        FnTool {
            name: "read_panel_data",
            description: "Read the newest points a dashboard panel has collected, oldest first. For a panel with `response_value` a point is one time bucket, and `responses`, `without_value` and `hidden` count the responses behind them; `waiting_for_confirmation` means the user has not confirmed it yet, so nothing is collected. Secret values appear as `{{name}}`.",
            parameters: || {
                let mut properties = panel_properties();
                properties["limit"] = json!({"type": "integer", "description": "Default 100, at most 1000"});
                object_schema(properties, &["collection", "name"])
            },
            label: |args| format!("Read panel {}", shown(args, "name")),
            run: read_panel_data,
        },
    ]
}
