//! `delete_entry`: what `delete_item` cannot reach, since it is no item of the tree. An example, a panel or a check
//! asks like deleting a request and goes to the trash like one (`workspace_trash_entries`). An environment has no trash, so it is
//! asked about whatever the permissions and settings say, a production environment is never deleted here, and the default one only
//! when the call names the next.

use crate::agent_call_trail::not_allowed;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, path_arg, required_str, shown};
use crate::chat_change::{Change, apply_together, read_rel};
use crate::chat_change_capture::panel_rel;
use crate::collection_environment_store::{CollectionEnvironments, ENVIRONMENT_NOT_FOUND};
use crate::dashboard_panel_store::PanelRef;
use crate::environment_change::{EnvironmentChange, default_of};
use crate::mcp_action_question::ActionQuestion;
use crate::name_match::same_name;
use crate::response_examples_store::{EXAMPLES_SUFFIX, list_examples};
use crate::schedule_approvals::forget_approval;
use crate::schedule_job::JobId;
use crate::scheduled_check_store::{checks_rel, find_check, text_without_check};
use crate::value_panel_approvals::forget_confirmation;
use crate::workspace_trash_entries::{EntryPlace, drop_entry, keep_entry};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

pub(crate) const DELETE_ENTRY: &str = "delete_entry";

/// What one call deletes.
pub(crate) struct PlannedDeletion {
    pub changes: Vec<Change>,
    kind: String,
    /// The request or collection it belongs to, and its name there.
    place: String,
    name: String,
    /// The approval that ends with it.
    job: Option<JobId>,
    panel: Option<PanelRef>,
    /// For the trash: what it is, and its text. An environment has none.
    kept: Option<(EntryPlace, String)>,
}

fn only_with_its_own(args: &Value, kind: &str, known: &[&str]) -> Result<()> {
    let foreign = ["collection", "path", "name", "new_default"].into_iter().find(|key| !args[*key].is_null() && !known.contains(key));
    match foreign {
        Some(key) => bail!("\"{key}\" does not belong to kind \"{kind}\", which needs {}", known.iter().map(|key| format!("\"{key}\"")).collect::<Vec<_>>().join(" and ")),
        None => Ok(()),
    }
}

fn planned_environment(ctx: &ToolContext, args: &Value) -> Result<(String, String, Vec<Change>)> {
    let ws = &ctx.workspace;
    let collection = ws.collection_name(required_str(args, "collection")?)?;
    let store = CollectionEnvironments::open(ws, &collection)?;
    let wanted = required_str(args, "name")?;
    let name = store.find(wanted)?.with_context(|| format!("{ENVIRONMENT_NOT_FOUND}: {wanted}"))?;
    ensure!(!store.trusted.environment_policy(&name).0, "{name} is a production environment; only the user can delete it, in the app");
    let default = default_of(ws, &collection)?;
    let is_default = default.as_deref().is_some_and(|default| same_name(default, &name));
    let others: Vec<String> = store.list()?.into_iter().filter(|other| *other != name).collect();
    let next = match optional_str(args, "new_default")?.map(str::trim).filter(|next| !next.is_empty()) {
        Some(_) if !is_default => bail!("{name} is not the default environment, so leave out \"new_default\""),
        Some(next) => Some(others.iter().find(|other| same_name(other, next)).with_context(|| format!("{ENVIRONMENT_NOT_FOUND}: {next}, the new default one"))?.clone()),
        None if is_default && !others.is_empty() => bail!("{name} is the default environment of {collection}: name the one that takes its place in \"new_default\" ({})", others.join(", ")),
        None => None,
    };
    let mut changes: Vec<Change> = next.map(|after| Change::Environment(EnvironmentChange::Default { collection: collection.clone(), before: default, after })).into_iter().collect();
    changes.push(Change::Environment(EnvironmentChange::Delete { collection: collection.clone(), name: name.clone(), kept: None }));
    Ok((collection, name, changes))
}

/// Nothing is written.
pub(crate) fn planned_deletion(ctx: &ToolContext, args: &Value) -> Result<PlannedDeletion> {
    let ws = &ctx.workspace;
    let kind = required_str(args, "kind")?.to_string();
    let gone = |rel: String, what: String| {
        let before = read_rel(ws, &rel).with_context(|| format!("not found: {what}"))?;
        anyhow::Ok((before.clone(), vec![Change::File { rel, before: Some(before), after: None }]))
    };
    let planned = |changes, place: String, name: String| PlannedDeletion { changes, kind: kind.clone(), place, name, job: None, panel: None, kept: None };
    Ok(match kind.as_str() {
        "example" => {
            only_with_its_own(args, &kind, &["path", "name"])?;
            let (path, wanted) = (path_arg(args, "path")?, required_str(args, "name")?.trim());
            let label = list_examples(ws, &path)?.into_iter().find(|label| same_name(label, wanted)).with_context(|| format!("{path} has no example \"{wanted}\""))?;
            let (text, changes) = gone(format!("{path}{EXAMPLES_SUFFIX}/{label}.json"), format!("example {label} of {path}"))?;
            PlannedDeletion { kept: Some((EntryPlace::Example { path: path.to_string(), name: label.clone() }, text)), ..planned(changes, path.to_string(), label) }
        }
        "panel" => {
            only_with_its_own(args, &kind, &["collection", "name"])?;
            let id = PanelRef::new(&ws.collection_name(required_str(args, "collection")?)?, required_str(args, "name")?)?;
            let (text, changes) = gone(panel_rel(&id), format!("panel {}", id.key()))?;
            let kept = Some((EntryPlace::Panel { collection: id.collection.clone(), name: id.name.clone() }, text));
            PlannedDeletion { kept, job: Some(JobId::Panel(id.clone())), panel: Some(id.clone()), ..planned(changes, id.collection, id.name) }
        }
        "check" => {
            only_with_its_own(args, &kind, &["path"])?;
            let path = path_arg(args, "path")?;
            let check = find_check(ws, &path).with_context(|| format!("{path} has no scheduled check"))?;
            let rel = checks_rel(path.collection());
            let changes = vec![Change::File { before: read_rel(ws, &rel), after: Some(text_without_check(ws, &path)?), rel }];
            let kept = Some((EntryPlace::Check { path: check.request.clone() }, serde_json::to_string_pretty(&check)?));
            PlannedDeletion { kept, job: Some(JobId::Check(check.request.clone())), ..planned(changes, check.request, String::new()) }
        }
        "environment" => {
            only_with_its_own(args, &kind, &["collection", "name", "new_default"])?;
            let (collection, name, changes) = planned_environment(ctx, args)?;
            planned(changes, collection, name)
        }
        other => bail!("unknown kind \"{other}\"; known are example, panel, check and environment. Requests and folders are deleted with delete_item"),
    })
}

/// Asks, deletes, and tells what was changed.
pub(crate) fn delete_entry(ctx: &ToolContext, args: &Value) -> Result<(Value, Vec<Change>)> {
    let ws = &ctx.workspace;
    let PlannedDeletion { mut changes, kind, place, name, job, panel, kept } = planned_deletion(ctx, args)?;
    let mut out = json!({"deleted": true, "kind": kind, "of": place});
    if !name.is_empty() {
        out["name"] = json!(name);
    }
    let question = ActionQuestion::of_call(ctx, DELETE_ENTRY, args)?;
    ctx.agent.note_summary(&question.summary);
    if let Some(why) = not_allowed(|| (ctx.confirm_delete)(&question)) {
        (out["deleted"], out["reason"]) = (json!(false), json!(why));
        return Ok((out, Vec::new()));
    }
    question.ensure_unchanged(ctx, DELETE_ENTRY, args)?;
    // First, so that nothing left behind by a failure could run: the same file put back later waits for the user.
    job.iter().try_for_each(|job| forget_approval(ws, job))?;
    panel.iter().try_for_each(|panel| forget_confirmation(ws, panel))?;
    let trash_id = kept.map(|(place, text)| keep_entry(ws, &place, &text)).transpose()?;
    if let Err(error) = apply_together(&mut changes, ws) {
        trash_id.iter().for_each(|id| drop_entry(ws, id));
        return Err(error);
    }
    out["note"] = json!(if trash_id.is_some() { "Moved to the trash; restore_item with this trash_id brings it back, without an approval of the user." } else { "There is no trash for this; the user can undo it in the app until it is closed." });
    if let Some(id) = trash_id {
        out["trash_id"] = json!(id);
    }
    Ok((out, changes))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: DELETE_ENTRY,
        description: "Delete something that is no request or folder (for those: delete_item): a response example (`path` of the request, `name`), a dashboard panel (`collection`, `name`), a scheduled check (`path` of its request or folder) or an environment (`collection`, `name`). An example, panel or check goes to the trash (`restore_item` with the `trash_id` undoes it, without an approval it had). An environment has no trash, so deleting one always asks the user, for its secrets and cookies go with it; a production environment only the user can delete, and the default one goes only when `new_default` names the environment that takes its place.",
        parameters: || {
            object_schema(
                json!({
                    "kind": {"type": "string", "enum": ["example", "panel", "check", "environment"]},
                    "collection": {"type": "string", "description": "Of a panel or environment"},
                    "path": {"type": "string", "description": "Of an example or check: the saved request (for a check also a folder)"},
                    "name": {"type": "string", "description": "Name of the example, panel or environment"},
                    "new_default": {"type": "string", "description": "When the default environment is deleted while there are others: the one that becomes the default"}
                }),
                &["kind"],
            )
        },
        label: |args| {
            let place = args["path"].as_str().unwrap_or(shown(args, "collection"));
            match args["name"].as_str() {
                Some(name) => format!("Delete {} {name} of {place}", shown(args, "kind")),
                None => format!("Delete {} of {place}", shown(args, "kind")),
            }
        },
        run: |ctx, args| Ok(delete_entry(ctx, args)?.0),
    }
}
