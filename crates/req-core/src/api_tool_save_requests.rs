//! `save_requests`: many requests and folders in one call. Each item is planned by the code of `save_request`; they are
//! written together or not at all, and the user is asked once about all of them.

use crate::action_plan::request_change;
use crate::api_tool_hooks::note_written;
use crate::api_tool_items::{PATH_HELP, planned_request};
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, path_arg};
use crate::api_tool_request_schema::request_schema;
use crate::chat_change::{Change, apply_together, color_of};
use crate::chat_change_capture::missing_folders;
use crate::folder_colors::{FOLDER_COLOR_NAMES, color_argument};
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::request_model::RequestDoc;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Requests and folders of one call of a tool that writes many.
pub(crate) const MAX_ITEMS_PER_CALL: usize = 500;
/// Text of one such call.
pub(crate) const MAX_BYTES_PER_CALL: usize = 512 * 1024;

pub(crate) fn ensure_items_fit(count: usize) -> Result<()> {
    ensure!(count <= MAX_ITEMS_PER_CALL, "these are {count} requests and folders; at most {MAX_ITEMS_PER_CALL} are possible in one call. Split it up");
    Ok(())
}

pub(crate) fn ensure_bytes_fit(bytes: usize) -> Result<()> {
    ensure!(bytes <= MAX_BYTES_PER_CALL, "this is {} KB of text; at most {} KB are possible in one call. Split it up", bytes.div_ceil(1024), MAX_BYTES_PER_CALL >> 10);
    Ok(())
}

pub(crate) struct Batch {
    /// Each with the colour it gets; `Some(None)` takes one away.
    folders: Vec<(ItemPath, Option<Option<&'static str>>)>,
    requests: Vec<(ItemPath, RequestDoc, bool)>,
}

fn list<'a>(args: &'a Value, key: &str) -> Result<&'a [Value]> {
    match &args[key] {
        Value::Null => Ok(&[]),
        Value::Array(items) => Ok(items),
        _ => anyhow::bail!("\"{key}\" must be a list"),
    }
}

/// `"path"`, or `{"path": …, "color": …}`.
fn planned_folder(ctx: &ToolContext, item: &Value) -> Result<(ItemPath, Option<Option<&'static str>>)> {
    let Some(map) = item.as_object() else { return Ok((path_arg(&json!({"path": item}), "path")?, None)) };
    if let Some(unknown) = map.keys().find(|key| !matches!(key.as_str(), "path" | "color")) {
        anyhow::bail!("invalid field \"{unknown}\": a folder has \"path\" and \"color\" here");
    }
    let path = path_arg(item, "path")?;
    ctx.workspace.folder(&path)?;
    Ok((path, map.get("color").map(color_argument).transpose()?))
}

/// What the call would write. Fails for all when one item is not possible, and says which.
pub(crate) fn planned_batch(ctx: &ToolContext, args: &Value) -> Result<Batch> {
    let (requests, folders) = (list(args, "requests")?, list(args, "folders")?);
    ensure!(!requests.is_empty() || !folders.is_empty(), "there is nothing to save: \"requests\" and \"folders\" are empty");
    ensure_items_fit(requests.len() + folders.len())?;
    ensure_bytes_fit(args.to_string().len())?;
    let mut seen = BTreeSet::new();
    let mut request = |item: &Value| {
        let (path, doc, created) = planned_request(ctx, item)?;
        ensure!(!ctx.workspace.is_websocket(&path), "there is a WebSocket at {path}");
        ensure!(seen.insert(fold(path.as_str())), "{path} is in the list twice");
        Ok((path, doc, created))
    };
    let requests = requests.iter().enumerate().map(|(at, item)| request(item).with_context(|| format!("requests[{at}]"))).collect::<Result<Vec<_>>>()?;
    let folder = |(at, item): (usize, &Value)| planned_folder(ctx, item).with_context(|| format!("folders[{at}]"));
    Ok(Batch { folders: folders.iter().enumerate().map(folder).collect::<Result<_>>()?, requests })
}

impl Batch {
    /// Folders first, outermost first; those that are there already are left out.
    pub fn changes(&self, ctx: &ToolContext) -> Result<Vec<Change>> {
        let ws = &ctx.workspace;
        let mut changes = Vec::new();
        let mut made = BTreeSet::new();
        let named: BTreeSet<String> = self.folders.iter().map(|(path, _)| fold(path.as_str())).collect();
        let missing = self.folders.iter().map(|(path, _)| missing_folders(ws, path, true)).chain(self.requests.iter().map(|(path, ..)| missing_folders(ws, path, false)));
        for rel in missing.flatten().filter(|rel| made.insert(fold(rel))) {
            changes.push(Change::Folder { implicit: !named.contains(&fold(&rel)), rel });
        }
        for (path, doc, _) in &self.requests {
            changes.push(request_change(ws, path, doc)?);
        }
        for (folder, color) in &self.folders {
            if let Some(color) = color {
                changes.push(Change::Color { folder: folder.clone(), before: color_of(ws, folder), after: color.map(String::from) });
            }
        }
        Ok(changes)
    }
}

fn save_requests(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let batch = planned_batch(ctx, args)?;
    let before: Vec<_> = batch.requests.iter().map(|(path, _, created)| if *created { Default::default() } else { ctx.workspace.read_request(path).map(|doc| doc.hooks).unwrap_or_default() }).collect();
    apply_together(&mut batch.changes(ctx)?, &ctx.workspace)?;
    let saved: Vec<Value> = batch
        .requests
        .iter()
        .zip(&before)
        .map(|((path, doc, created), before)| {
            // Not the whole request: the agent has just written it, and there may be hundreds.
            let mut out = json!({"path": path.as_str(), "created": created, "method": doc.method, "url": doc.url});
            note_written(&mut out, ctx, path, true, before, &doc.hooks);
            out
        })
        .collect();
    let created = batch.requests.iter().filter(|(.., created)| *created).count();
    let folders: Vec<&str> = batch.folders.iter().map(|(path, _)| path.as_str()).collect();
    Ok(json!({"saved": true, "created": created, "changed": saved.len() - created, "folders": folders, "requests": saved}))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: "save_requests",
        description: "Create or update many requests, and folders, in one call: use it instead of repeated save_request for a whole API. Each item works like one save_request (for an existing request only the given fields change). All of them are saved or, when one is not possible or the user says no, none; the user is asked once and sees the whole list. At most 500 items and 512 KB per call. Parent folders are created; `folders` is for folders that stay empty and for folders, new or not, that get a colour.",
        parameters: || {
            let item = object_schema(json!({"path": {"type": "string", "description": PATH_HELP}, "request": request_schema(), "copy_from": {"type": "string", "description": "As in save_request; a request saved by this very call cannot be copied yet"}}), &["path"]);
            object_schema(
                json!({
                    "requests": {"type": "array", "items": item},
                    "folders": {
                        "type": "array",
                        "items": {"anyOf": [{"type": "string"}, object_schema(json!({"path": {"type": "string"}, "color": {"type": ["string", "null"], "description": format!("{}; null for none", FOLDER_COLOR_NAMES.join(", "))}}), &["path"])]},
                        "description": "Folders to create, optional: a path, or a path with the colour the folder has in the tree"
                    }
                }),
                &["requests"],
            )
        },
        label: |args| format!("Save {} requests", args["requests"].as_array().map_or(0, Vec::len)),
        run: save_requests,
    }
}
