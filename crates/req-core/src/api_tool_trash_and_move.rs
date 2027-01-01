//! Tools to bring a deleted item back and to move items between folders.

use crate::api_tool_item_guard::ensure_item_path;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, path_arg, required_str, shown};
use crate::chat_change::{Change, apply_together};
use crate::item_path::ItemPath;
use crate::workspace_trash::{TrashEntry, list_trash, restore};
use crate::workspace_trash_entries::{EntryPlace, TrashedEntry, trashed_entries, trashed_entry};
use crate::workspace_store::Workspace;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};

pub(crate) fn trash_entry(ctx: &ToolContext, args: &Value) -> Result<TrashEntry> {
    let id = required_str(args, "trash_id")?;
    let entry = list_trash(&ctx.workspace)?.into_iter().find(|e| e.id == id).ok_or_else(|| anyhow!("nothing in the trash has id \"{id}\""))?;
    ensure_item_path(&entry.path)?;
    Ok(entry)
}

/// What `restore_item` takes; what lies there of an environment is not for the item tools.
fn list_deleted(ctx: &ToolContext, _: &Value) -> Result<Value> {
    let kind = |entry: &TrashEntry| match (entry.is_folder, entry.path.parent()) {
        (false, _) => "request",
        (true, Some(_)) => "folder",
        (true, None) => "collection",
    };
    let entries = list_trash(&ctx.workspace)?;
    let items = entries.iter().filter(|entry| ensure_item_path(&entry.path).is_ok());
    let mut rows: Vec<(u64, Value)> = items.map(|entry| (entry.deleted_at_ms, json!({"trash_id": entry.id, "path": entry.path.as_str(), "kind": kind(entry), "deleted_at_ms": entry.deleted_at_ms}))).collect();
    rows.extend(trashed_entries(&ctx.workspace)?.iter().map(|entry| (entry.deleted_at_ms, entry_row(entry))));
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    Ok(json!({"items": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>()}))
}

/// The request, folder or collection it belongs to is its `path`.
fn entry_row(entry: &TrashedEntry) -> Value {
    let mut row = match &entry.place {
        EntryPlace::Example { path, name } => json!({"path": path, "kind": "example", "name": name}),
        EntryPlace::Panel { collection, name } => json!({"path": collection, "kind": "panel", "name": name}),
        EntryPlace::Check { path } => json!({"path": path, "kind": "check"}),
    };
    (row["trash_id"], row["deleted_at_ms"]) = (json!(entry.id), json!(entry.deleted_at_ms));
    row
}

/// The change that `args` asks for when they name an example, a panel or a check; `None` = an item, or nothing.
pub(crate) fn planned_entry_restore(ws: &Workspace, args: &Value) -> Result<Option<(TrashedEntry, Change)>> {
    let Some(entry) = trashed_entry(ws, required_str(args, "trash_id")?)? else { return Ok(None) };
    let change = entry.restored(ws)?;
    Ok(Some((entry, change)))
}

/// Does it, and tells what was changed. It has no yes of the user any more.
pub(crate) fn restore_entry(ctx: &ToolContext, (entry, change): (TrashedEntry, Change)) -> Result<(Value, Vec<Change>)> {
    let mut changes = vec![change];
    apply_together(&mut changes, &ctx.workspace)?;
    let mut out = entry_row(&entry);
    out["restored"] = json!(true);
    if !matches!(entry.place, EntryPlace::Example { .. }) {
        out["note"] = json!("It may wait for the user's approval again: list_dashboard_panels and list_scheduled_checks say so.");
    }
    Ok((out, changes))
}

fn restore_item(ctx: &ToolContext, args: &Value) -> Result<Value> {
    if let Some(planned) = planned_entry_restore(&ctx.workspace, args)? {
        return Ok(restore_entry(ctx, planned)?.0);
    }
    let entry = trash_entry(ctx, args)?;
    let path = restore(&ctx.workspace, &entry)?;
    Ok(json!({"restored": true, "path": path.as_str(), "original_path": entry.path.as_str()}))
}

fn to_parent(args: &Value) -> Result<Option<ItemPath>> {
    optional_str(args, "to_parent")?.filter(|p| !p.trim().is_empty()).map(ItemPath::parse).transpose()
}

/// Where the item is and where it will be.
pub(crate) fn planned_move(args: &Value) -> Result<(ItemPath, ItemPath)> {
    let from = path_arg(args, "from")?;
    // Neither the chosen folder nor the resulting path may be a protected one.
    let to = match to_parent(args)? {
        Some(parent) => {
            ensure_item_path(&parent)?;
            parent.join(from.name())?
        }
        None => ItemPath::parse(from.name())?,
    };
    ensure_item_path(&to)?;
    Ok((from, to))
}

fn move_item(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let (from, _) = planned_move(args)?;
    let to_parent = to_parent(args)?;
    let index = match &args["index"] {
        Value::Null => None,
        value => Some(value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| anyhow!("argument \"index\" must be a non-negative integer"))?),
    };
    let path = ctx.workspace.move_item(&from, to_parent.as_ref(), index)?;
    Ok(json!({"moved": true, "from": from.as_str(), "path": path.as_str()}))
}

pub(crate) fn tools() -> Vec<FnTool> {
    vec![
        FnTool {
            name: "restore_item",
            description: "Bring back a deleted request, folder, response example, dashboard panel or scheduled check using the `trash_id` that `delete_item` or `delete_entry` returned or `list_trash` lists. A request or folder whose old path is taken is restored as `name (restored)`, and the result has the actual path; one of the others only comes back to a free place. A panel or check has lost the user's approval.",
            parameters: || object_schema(json!({"trash_id": {"type": "string", "description": "The `trash_id` from `delete_item`, `delete_entry` or `list_trash`"}}), &["trash_id"]),
            label: |args| format!("Restore from trash {}", shown(args, "trash_id")),
            run: restore_item,
        },
        FnTool {
            name: "move_item",
            description: "Move a request or folder into another folder or to the workspace root, and/or change its position among its siblings. Fails when the destination already has an item of that name, or when a folder would move into itself.",
            parameters: || {
                object_schema(
                    json!({
                        "from": {"type": "string", "description": "Path of the item to move"},
                        "to_parent": {"type": "string", "description": "Destination folder path; omit or leave empty for the workspace root"},
                        "index": {"type": "integer", "minimum": 0, "description": "0-based position in the destination; omit to keep the default order"}
                    }),
                    &["from"],
                )
            },
            label: |args| format!("Move {}", shown(args, "from")),
            run: move_item,
        },
        FnTool {
            name: "list_trash",
            description: "What restore_item can bring back, newest first: deleted requests, folders, collections, response examples, dashboard panels and scheduled checks, each with `trash_id`, the `path` it had (of an example or check its request or folder, of a panel its collection), its kind and when it was deleted. They are kept for 30 days.",
            parameters: || object_schema(json!({}), &[]),
            label: |_| "List the trash".into(),
            run: list_deleted,
        },
    ]
}
