//! Runs one write tool and records what it changed, from what was there before and after.

use crate::api_tool_delete_entry::{DELETE_ENTRY, delete_entry};
use crate::api_tool_environments::known_environment;
use crate::api_tool_folder_settings::planned_settings;
use crate::api_tool_import_collection::{IMPORT_COLLECTION, import_collection};
use crate::api_tool_order_items::{ORDER_ITEMS, order_captured};
use crate::api_tool_scheduled_checks::{SAVE_CHECK, save_scheduled_check};
use crate::api_tool_save_environment::{SAVE_ENVIRONMENT, save_environment};
use crate::api_tool_save_example::{SAVE_EXAMPLE, save_response_example};
use crate::api_tool_registry::{ToolContext, default_registry, path_arg, required_str};
use crate::api_tool_save_requests::planned_batch;
use crate::api_tool_trash_and_move::{planned_entry_restore, restore_entry};
use crate::chat_change::{Change, Orders, read_rel};
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::{CollectionSettings, SETTINGS_FILE};
use crate::dashboard_panel_store::{DASHBOARDS_DIR, PANEL_SUFFIX, PanelRef};
use crate::dashboard_panel_rename::planned_rename;
use crate::environment_store::Environment;
use crate::folder_settings::FOLDER_FILE;
use crate::item_path::ItemPath;
use crate::variable_edit::{SET_VARIABLE, SET_VARIABLES, SetCall};
use crate::workspace_store::{REQUEST_SUFFIX, Workspace};
use anyhow::Result;
use serde_json::Value;

/// Tools that change files of the workspace.
pub fn is_write_tool(name: &str) -> bool {
    is_environment_or_schedule_tool(name) || matches!(name, "save_request" | "save_requests" | "save_response_example" | "import_collection" | "save_folder_settings" | "import_curl" | "create_folder" | "rename_item" | "move_item" | "delete_item" | "restore_item" | "set_environment_variable" | "set_variables" | "save_dashboard_panel" | ORDER_ITEMS)
}

fn is_environment_or_schedule_tool(name: &str) -> bool {
    matches!(name, SAVE_ENVIRONMENT | SAVE_CHECK | DELETE_ENTRY)
}

/// Parents of `path` (and `path` itself when `inclusive`) that do not exist yet, outermost first.
pub(crate) fn missing_folders(ws: &Workspace, path: &ItemPath, inclusive: bool) -> Vec<String> {
    let parts: Vec<&str> = path.parts().collect();
    let count = if inclusive { parts.len() } else { parts.len() - 1 };
    (1..=count).map(|n| parts[..n].join("/")).filter(|rel| !ws.root().join(rel).is_dir()).collect()
}

/// The settings file of `folder`, relative to the workspace.
pub(crate) fn folder_settings_rel(folder: &ItemPath) -> String {
    format!("{folder}/{}", if folder.parent().is_none() { SETTINGS_FILE } else { FOLDER_FILE })
}

/// The file of a panel, relative to the workspace.
pub(crate) fn panel_rel(id: &PanelRef) -> String {
    format!("{}/{DASHBOARDS_DIR}/{}{PANEL_SUFFIX}", id.collection, id.name)
}

fn orders(ws: &Workspace, parents: &[Option<ItemPath>]) -> Orders {
    let mut out: Orders = Vec::new();
    for parent in parents {
        let rel = parent.as_ref().map_or_else(|| "order.json".to_string(), |p| format!("{p}/order.json"));
        if !out.iter().any(|(r, _)| *r == rel) {
            let content = read_rel(ws, &rel);
            out.push((rel, content));
        }
    }
    out
}

pub(crate) fn environment_of(ws: &Workspace, collection: &str, name: &str) -> Option<Environment> {
    let store = CollectionEnvironments::open(ws, collection).ok()?;
    store.find(name).ok()?.and_then(|found| store.load(&found).ok())
}

/// `run` of the tool plus the changes it made (empty when it failed or changed nothing).
pub fn run_captured(ctx: &ToolContext, name: &str, args: &Value) -> Result<(Value, Vec<Change>)> {
    let ws = &ctx.workspace;
    let run = || default_registry().run(ctx, name, args);
    match name {
        "save_request" | "import_curl" => {
            let path = path_arg(args, "path")?;
            let rel = format!("{path}{REQUEST_SUFFIX}");
            let before = read_rel(ws, &rel);
            let missing = missing_folders(ws, &path, false);
            let result = run()?;
            let after = read_rel(ws, &rel);
            let mut changes: Vec<Change> = missing.into_iter().map(|rel| Change::Folder { rel, implicit: true }).collect();
            changes.push(Change::File { rel, before, after });
            Ok((result, changes))
        }
        IMPORT_COLLECTION => import_collection(ctx, args),
        SAVE_EXAMPLE => save_response_example(ctx, args),
        ORDER_ITEMS => order_captured(ctx, args),
        SAVE_ENVIRONMENT => save_environment(ctx, args),
        SAVE_CHECK => save_scheduled_check(ctx, args),
        DELETE_ENTRY => delete_entry(ctx, args),
        "save_requests" => {
            let changes = planned_batch(ctx, args)?.changes(ctx)?;
            Ok((run()?, changes))
        }
        "save_folder_settings" => {
            let plan = planned_settings(ctx, args)?;
            if plan.settings.is_some() && plan.folder.parent().is_none() {
                // Taking the change back must not take the collection's id with it.
                CollectionSettings::load_or_create(ws, plan.folder.as_str())?;
            }
            let mut changes = plan.changes(ws)?;
            let result = run()?;
            for change in &mut changes {
                if let Change::File { rel, after, .. } = change {
                    *after = read_rel(ws, rel);
                }
            }
            Ok((result, changes))
        }
        "save_dashboard_panel" => {
            if let Some(rename) = planned_rename(ctx, args)? {
                return Ok((run()?, vec![rename.change()]));
            }
            let rel = panel_rel(&PanelRef::new(required_str(args, "collection")?, required_str(args, "name")?)?);
            let before = read_rel(ws, &rel);
            let result = run()?;
            let after = read_rel(ws, &rel);
            Ok((result, vec![Change::File { rel, before, after }]))
        }
        "create_folder" => {
            let path = path_arg(args, "path")?;
            let missing = missing_folders(ws, &path, true);
            let result = run()?;
            let changes = missing.into_iter().map(|rel| Change::Folder { implicit: rel != path.as_str(), rel }).collect();
            Ok((result, changes))
        }
        "rename_item" | "move_item" => {
            let from = path_arg(args, "from")?;
            let target = match name {
                "rename_item" => path_arg(args, "to")?.parent(),
                _ => args["to_parent"].as_str().filter(|p| !p.trim().is_empty()).map(ItemPath::parse).transpose()?,
            };
            let orders = orders(ws, &[from.parent(), target]);
            let result = run()?;
            let (to, position) = match name {
                "rename_item" => (path_arg(args, "to")?, None),
                _ => (ItemPath::parse(required_str(&result, "path")?)?, Some(args["index"].as_u64().and_then(|n| usize::try_from(n).ok()))),
            };
            Ok((result, vec![Change::Move { from, to, position, orders }]))
        }
        "delete_item" => {
            let path = path_arg(args, "path")?;
            let orders = orders(ws, &[path.parent()]);
            let result = run()?;
            let trash_id = result["trash_id"].as_str().map(String::from);
            let changes = trash_id.map(|id| Change::Delete { path, trash_id: Some(id), orders }).into_iter().collect();
            Ok((result, changes))
        }
        "restore_item" => {
            if let Some(planned) = planned_entry_restore(ws, args)? {
                return restore_entry(ctx, planned);
            }
            let result = run()?;
            let path = ItemPath::parse(required_str(&result, "path")?)?;
            let trash_id = required_str(args, "trash_id")?.to_string();
            Ok((result, vec![Change::Restore { path, trash_id }]))
        }
        SET_VARIABLE | SET_VARIABLES => {
            let SetCall { collection, environment, edits } = SetCall::of(ctx, name, args)?;
            // Also the secrets of an environment whose file is missing: undo has to bring them back.
            let before = known_environment(ws, &collection, &environment);
            let result = run()?;
            let after = environment_of(ws, &collection, &environment);
            Ok((result, vec![Change::Variables { collection, environment, edits, before, after }]))
        }
        _ => Ok((run()?, Vec::new())),
    }
}
