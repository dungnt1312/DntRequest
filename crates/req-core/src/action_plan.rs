//! What a tool call of an agent would do, worked out without doing it: the change it would make, from the same
//! functions the tool itself uses, and from that the words for the user. Two calls of `summary_of_call` give
//! equal results only while nothing the change is based on is different, which is how a yes is bound to
//! what was shown (`mcp_action_question`).

use crate::action_summary::{ActionSummary, SummaryPlace, SummaryWriter, counted, name_list};
use crate::action_summary_changes::describe_changes;
use crate::action_summary_environments::environment_state;
use crate::action_summary_rows::without_password;
use crate::agent_environment_choice::{AmbiguousEnvironment, environment_of_call, environment_text};
use crate::agent_tool_gate::UNREADABLE;
use crate::api_tool_cookies::cookies_to_clear;
use crate::api_tool_dashboard::planned_panel;
use crate::api_tool_delete_entry::{DELETE_ENTRY, planned_deletion};
use crate::api_tool_environments::{ensure_possible, known_environment};
use crate::api_tool_folder_settings::planned_settings;
use crate::api_tool_import_collection::{IMPORT_COLLECTION, ImportCall};
use crate::api_tool_items::{planned_import, planned_request};
use crate::api_tool_order_items::{ORDER_ITEMS, planned_order};
use crate::api_tool_save_example::{SAVE_EXAMPLE, planned_example_changes};
use crate::api_tool_save_environment::{SAVE_ENVIRONMENT, planned_environment};
use crate::api_tool_save_requests::planned_batch;
use crate::api_tool_refresh_panel::{REFRESH_PANEL, refreshable};
use crate::api_tool_scheduled_checks::{SAVE_CHECK, planned_check};
use crate::api_tool_registry::{ToolContext, optional_str, path_arg};
use crate::api_tool_send::{Wanted, environment_of_send, wanted};
use crate::api_tool_trash_and_move::{planned_entry_restore, planned_move, trash_entry};
use crate::chat_change::{Change, read_rel};
use crate::chat_change_capture::{is_write_tool, panel_rel};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::dashboard_panel_rename::planned_rename;
use crate::environment_change::EnvironmentChange;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::project_ref::ProjectKey;
use crate::request_address::{AddressScope, named_origin};
use crate::request_model::RequestDoc;
use crate::variable_edit::{SET_VARIABLE, SET_VARIABLES, SetCall, VariableEdit};
use crate::workspace_store::{REQUEST_SUFFIX, Workspace};
use anyhow::{Result, anyhow, ensure};
use serde_json::Value;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Files looked at in a folder: a whole project may be the workspace.
const MAX_FILES: usize = 20_000;

pub(crate) fn request_change(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<Change> {
    let rel = format!("{path}{REQUEST_SUFFIX}");
    Ok(Change::File { before: read_rel(ws, &rel), after: Some(serde_json::to_string_pretty(doc)?), rel })
}

/// The changes a write or delete tool would make; none for the other tools. Fails like the tool would.
fn planned_changes(ctx: &ToolContext, name: &str, args: &Value) -> Result<Vec<Change>> {
    let ws = &ctx.workspace;
    Ok(vec![match name {
        // It gets here only when it is not possible, to say why.
        IMPORT_COLLECTION => return Ok(ImportCall::plan(ctx, args)?.into_changes()),
        SAVE_EXAMPLE => return planned_example_changes(ctx, ws, args),
        SAVE_CHECK => planned_check(ctx, ws, args)?.1,
        DELETE_ENTRY => return Ok(planned_deletion(ctx, args)?.changes),
        SAVE_ENVIRONMENT => return Ok(planned_environment(ctx, args, None)?.changes),
        "save_requests" => return planned_batch(ctx, args)?.changes(ctx),
        "save_request" => {
            let (path, doc, _) = planned_request(ctx, args)?;
            request_change(ws, &path, &doc)?
        }
        "import_curl" => {
            let (path, doc, _) = planned_import(args)?;
            request_change(ws, &path, &doc)?
        }
        ORDER_ITEMS => planned_order(ws, args)?,
        "save_folder_settings" => return planned_settings(ctx, args)?.changes(ws),
        "save_dashboard_panel" => {
            if let Some(rename) = planned_rename(ctx, args)? {
                return Ok(vec![rename.change()]);
            }
            let (id, panel) = planned_panel(ctx, args)?;
            let rel = panel_rel(&id);
            Change::File { before: read_rel(ws, &rel), after: Some(serde_json::to_string_pretty(&panel)?), rel }
        }
        "create_folder" => Change::Folder { rel: path_arg(args, "path")?.to_string(), implicit: false },
        "rename_item" | "move_item" => {
            let (from, to) = if name == "rename_item" { (path_arg(args, "from")?, path_arg(args, "to")?) } else { planned_move(args)? };
            ensure!(ws.exists(&from), "request or folder not found: {from}");
            // Windows names ignore case, so `login` may become `Login`.
            ensure!(same_name(from.as_str(), to.as_str()) || !ws.exists(&to), "already exists: {to}");
            if let Some(parent) = to.parent().filter(|_| name == "move_item") {
                ensure!(ws.root().join(parent.as_str()).is_dir(), "no folder found at {parent}");
            }
            Change::Move { from, to, position: None, orders: Vec::new() }
        }
        "delete_item" => {
            let path = path_arg(args, "path")?;
            ensure!(ws.exists(&path), "request or folder not found: {path}");
            Change::Delete { path, trash_id: None, orders: Vec::new() }
        }
        "restore_item" => {
            if let Some((_, change)) = planned_entry_restore(ws, args)? {
                return Ok(vec![change]);
            }
            let entry = trash_entry(ctx, args)?;
            Change::Restore { path: entry.path, trash_id: entry.id }
        }
        SET_VARIABLE | SET_VARIABLES => {
            let SetCall { collection, environment, edits } = SetCall::of(ctx, name, args)?;
            // Setting a secret again replaces it, also while its file is missing.
            let before = known_environment(ws, &collection, &environment);
            if name == SET_VARIABLES {
                ensure_possible(before.as_ref(), &edits)?;
            }
            Change::Variables { collection, environment, edits, before, after: None }
        }
        _ => return Ok(Vec::new()),
    }])
}

/// Name, size and time of every file below `dir`, links not followed.
fn list_files(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let changed = meta.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).unwrap_or_default().as_nanos();
        out.push(format!("{}|{}|{changed}", entry.path().display(), if meta.is_file() { meta.len() } else { 0 }));
        if meta.is_dir() {
            list_files(&entry.path(), out);
        }
    }
}

/// What is at `path` now.
fn item_state(ws: &Workspace, path: &ItemPath) -> String {
    let file = ws.item_file(path).ok().and_then(|file| std::fs::read_to_string(file).ok());
    if let Some(text) = file {
        return text;
    }
    let mut files = Vec::new();
    list_files(&ws.root().join(path.as_str()), &mut files);
    files.sort();
    files.join("\n")
}

fn change_state(ws: &Workspace, change: &Change) -> String {
    match change {
        Change::File { before, .. } => before.clone().unwrap_or_default(),
        Change::Folder { rel, .. } => ws.root().join(rel).exists().to_string(),
        Change::Move { from, to, .. } => format!("{}\n{}", item_state(ws, from), from == to || ws.exists(to)),
        Change::Delete { path, .. } => item_state(ws, path),
        Change::Restore { path, trash_id } => format!("{trash_id} {}", ws.exists(path)),
        Change::Color { before, .. } => format!("{before:?}"),
        Change::RenamePanel(rename) => format!("{} {}", rename.before, ws.root().join(panel_rel(&rename.to)).exists()),
        Change::Order { before, after, .. } => format!("{before:?} {after:?}"),
        Change::NewEnvironment { collection, environment } => format!("{} {}", environment_state(ws, collection, &[]), serde_json::to_string(environment).unwrap_or_default()),
        Change::Environment(change) => match change {
            EnvironmentChange::Rename { collection, from, to } => environment_state(ws, collection, &[from, to]),
            EnvironmentChange::Default { collection, before, after } => environment_state(ws, collection, &before.iter().map(String::as_str).chain([after.as_str()]).collect::<Vec<_>>()),
            EnvironmentChange::Delete { collection, name, .. } => environment_state(ws, collection, &[name]),
        },
        Change::Variables { before, edits, .. } => {
            let old = |edit: &VariableEdit| before.as_ref().and_then(|e| e.variables.iter().find(|v| edit.is_of(v))).map(|v| (v.secret, v.enabled, &v.value));
            format!("{} {:?}", before.is_some(), edits.iter().map(old).collect::<Vec<_>>())
        }
    }
}

/// `state` of a call that uses `environment`: a yes to one is none to another.
fn bound_to(environment: Option<&str>, state: String) -> String {
    format!("{environment:?}\n{state}")
}

/// The tools that change no file.
fn describe_other(w: &mut SummaryWriter, ctx: &ToolContext, name: &str, args: &Value) -> Result<String> {
    let ws = &ctx.workspace;
    match name {
        "clear_cookies" => {
            let (environment, cookies) = cookies_to_clear(ctx, args)?;
            let of = match &environment {
                Some(used) => format!("of environment {}", environment_text(ctx, args["collection"].as_str(), Some(used))),
                None => "without an environment".to_string(),
            };
            w.say("Deletes", format!("{} {of}: {}", counted(cookies.len(), "cookie"), name_list(cookies.iter().map(|c| c.name.as_str()))));
            w.say("Undo", "not possible; the server may ask to log in again");
            Ok(bound_to(environment.as_deref(), cookies.iter().map(|c| format!("{} {} {}\n", c.domain, c.path, c.name)).collect()))
        }
        "send_request" => {
            let Wanted { doc, path, collection } = wanted(ws, args)?;
            let environment = environment_of_send(ctx, collection.as_deref(), args)?;
            let scope = match (&path, &collection) {
                (Some(path), _) => AddressScope::with(ws, path, environment.as_deref())?,
                (None, Some(collection)) => AddressScope::with(ws, &ItemPath::parse(collection)?.join("request")?, environment.as_deref())?,
                (None, None) => AddressScope::new(Default::default(), None),
            };
            // One that is not saved: its method and body may be as long as the agent likes.
            if path.is_some() {
                w.say("Sends", format!("{} {}", doc.method, without_password(doc.url.trim())));
            }
            w.say("Goes to", named_origin(&scope.address(&doc)));
            w.say("Environment", environment_text(ctx, collection.as_deref(), environment.as_deref()));
            w.arguments(args, if path.is_some() { &["path", "environment"] } else { &["environment"] });
            Ok(bound_to(environment.as_deref(), path.map(|path| item_state(ws, &path)).unwrap_or_default()))
        }
        REFRESH_PANEL => {
            let (_, panel, path) = refreshable(ctx, args)?;
            let (doc, environment) = (ws.read_request(&path)?, panel.environment.as_deref());
            w.say("Refreshes", format!("panel {}", panel.title));
            w.say("Sends", format!("{} {}", doc.method, without_password(doc.url.trim())));
            w.say("Goes to", named_origin(&AddressScope::with(ws, &path, environment)?.address(&doc)));
            w.say("Environment", environment_text(ctx, Some(path.collection()), environment));
            Ok(bound_to(environment, format!("{}\n{}", serde_json::to_string(&panel)?, item_state(ws, &path))))
        }
        "run_collection" => {
            let path = path_arg(args, "path")?;
            let environment = environment_of_call(ctx, path.collection(), optional_str(args, "environment")?)?;
            w.say("Sends", format!("the {} of {path}", counted(ws.request_paths_in(&path)?.len(), "request")));
            w.say("Environment", environment_text(ctx, Some(path.collection()), environment.as_deref()));
            w.arguments(args, &["path", "environment"]);
            Ok(bound_to(environment.as_deref(), item_state(ws, &path)))
        }
        _ => {
            w.arguments(args, &[]);
            Ok(String::new())
        }
    }
}

/// Fails when the secrets cannot be read, since then nothing can be shown safely, and when the call has to name its
/// environment, since then there is nothing to ask about.
pub(crate) fn summary_of_call(ctx: &ToolContext, name: &str, args: &Value) -> Result<ActionSummary> {
    let mask = workspace_secrets(&ctx.workspace).map_err(|_| anyhow!(UNREADABLE))?;
    if name == IMPORT_COLLECTION && let Ok(import) = ImportCall::plan(ctx, args) {
        return import.summary(ctx, &ctx.workspace, &mask, args);
    }
    let place = SummaryPlace { ws: &ctx.workspace, mask: &mask, environments: &ctx.environments };
    let mut w = SummaryWriter::new(&mask);
    let state = planned_changes(ctx, name, args).and_then(|changes| {
        if !is_write_tool(name) {
            return describe_other(&mut w, ctx, name, args);
        }
        describe_changes(&mut w, place, &changes);
        if changes.is_empty() {
            w.say("Changes", "nothing: all of it is there already");
        }
        Ok(changes.iter().map(|change| change_state(&ctx.workspace, change)).collect::<Vec<_>>().join("\n"))
    });
    if let Some(ambiguous) = state.as_ref().err().and_then(|error| error.downcast_ref::<AmbiguousEnvironment>()) {
        return Err(anyhow!(mask.mask(&ambiguous.to_string())));
    }
    // The user is asked all the same: the reason alone may be something the agent was not to learn.
    let state = state.unwrap_or_else(|error| {
        let reason = format!("{error:#}");
        w.say("Would fail", &reason);
        reason
    });
    Ok(w.finish(&[ProjectKey::of(&ctx.workspace).as_str().as_bytes(), name.as_bytes(), args.to_string().as_bytes(), state.as_bytes()]))
}
