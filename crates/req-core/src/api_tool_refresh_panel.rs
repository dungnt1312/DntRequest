//! `refresh_panel`: a panel now, as a send of the agent that asks for it: its policy, its row in the log, its questions. The
//! "Refresh now" of the app is a send of the user and is not reachable from here.

use crate::api_tool_dashboard::{panel_arg, waits_for_user};
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, shown};
use crate::api_tool_send::not_sent;
use crate::dashboard_panel_store::{Panel, PanelRef, load_panel};
use crate::item_path::ItemPath;
use crate::project_ref::ProjectKey;
use crate::schedule_job::store_points;
use crate::send_gateway::{SendContext, SendOutcome, send_saved};
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

const MAX_POINTS: usize = 100;

pub(crate) const REFRESH_PANEL: &str = "refresh_panel";

/// The panel and its request. Fails while the user has not said yes to the panel as it is now.
pub(crate) fn refreshable(ctx: &ToolContext, args: &Value) -> Result<(PanelRef, Panel, ItemPath)> {
    let id = panel_arg(args)?;
    let panel = load_panel(&ctx.workspace, &id)?;
    let waits = waits_for_user(&ctx.workspace, &id, &panel);
    ensure!(!waits, "panel {} waits: only the user can approve or confirm it, in the app. Nothing was sent. Tell the user", id.key());
    let path = ItemPath::parse(&panel.request)?;
    Ok((id, panel, path))
}

fn refresh(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let log = ctx.log.as_ref().ok_or_else(|| anyhow!("request log is not enabled"))?;
    let (id, panel, path) = refreshable(ctx, args)?;
    let doc = ctx.workspace.read_request(&path)?;
    let outcome = send_saved(&SendContext::of_tool(ctx), &path, &doc, panel.environment.as_deref(), ctx.caller);
    let SendOutcome::Sent { record, .. } = &outcome else { return Err(not_sent(&outcome, None)) };
    store_points(&ctx.workspace, log, &id, &panel, record).context("the request was sent, but the panel has no new points")?;
    let mut out = json!({"refreshed": true, "collection": id.collection, "name": id.name, "status": record.status});
    if panel.response_value.is_none() {
        let points = log.latest_samples(&ProjectKey::of(&ctx.workspace), &id.key())?;
        out["points"] = points.iter().take(MAX_POINTS).map(|(at_ms, x, y)| json!({"at_ms": at_ms, "x": x, "y": y})).collect();
    }
    if !record.hooks_for_agent.is_empty() {
        out["hooks"] = json!(record.hooks_for_agent);
    }
    Ok(out)
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: REFRESH_PANEL,
        description: "Refresh a dashboard panel now: its saved request is sent once with its environment, as a send of yours, so the environment's policy for you applies and the user may be asked. The result has the new points (at most 100; of a panel with `response_value` read them with read_panel_data). A panel that waits for the user's approval or confirmation is not refreshed.",
        parameters: || object_schema(json!({"collection": {"type": "string"}, "name": {"type": "string", "description": "Name from list_dashboard_panels"}}), &["collection", "name"]),
        label: |args| format!("Refresh panel {}", shown(args, "name")),
        run: refresh,
    }
}
