//! `search_requests`: "Search in workspace" for agents, which finds folders by their name too. Every request is masked before it is searched, not only what is
//! shown of it: else a hit would tell that a text is a part of a secret, and a secret could be spelled out piece by piece.

use crate::api_tool_folder_settings::mask_texts;
use crate::api_tool_item_guard::ensure_item_path;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, required_str, shown};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::workspace_search::{Matcher, SearchQuery, lines, snippet};
use crate::workspace_store::{Workspace, hidden_from_tree};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

const DEFAULT_HITS: u64 = 50;
const MAX_HITS: u64 = 200;

fn flag(args: &Value, key: &str) -> Result<bool> {
    match &args[key] {
        Value::Null => Ok(false),
        value => value.as_bool().with_context(|| format!("\"{key}\" must be true or false")),
    }
}

fn paths_of(ws: &Workspace, args: &Value) -> Result<Vec<ItemPath>> {
    let Some(text) = optional_str(args, "path")?.filter(|text| !text.trim().is_empty()) else { return ws.request_paths() };
    let path = ItemPath::parse(text)?;
    ensure_item_path(&path)?;
    let mut found = if ws.folder(&path)?.is_dir() { ws.request_paths_in(&path)? } else { Vec::new() };
    if ws.request_file(&path)?.is_file() {
        found.insert(0, path);
    } else if !ws.folder(&path)?.is_dir() {
        bail!("no request or folder found at {path}");
    }
    Ok(found)
}

/// The folders in the same place, without those of the app itself. Call after `paths_of`, which checks the path.
fn folders_of(ws: &Workspace, args: &Value) -> Result<Vec<ItemPath>> {
    let tops = match optional_str(args, "path")?.filter(|text| !text.trim().is_empty()) {
        None => ws.collection_paths()?,
        Some(text) => vec![ItemPath::parse(text)?],
    };
    let mut found = Vec::new();
    for top in tops {
        if ws.folder(&top)?.is_dir() {
            found.extend(ws.folder_paths(&top)?);
        }
    }
    found.retain(|path| ws.folder(path).is_ok_and(|folder| !hidden_from_tree(&folder, path)));
    Ok(found)
}

fn search(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let text = required_str(args, "text")?;
    ensure!(!text.trim().is_empty(), "\"text\" is empty");
    let limit = match &args["limit"] {
        Value::Null => DEFAULT_HITS,
        value => value.as_u64().filter(|limit| *limit > 0).context("\"limit\" must be a positive integer")?.min(MAX_HITS),
    } as usize;
    let matcher = Matcher::new(&SearchQuery { text: text.to_string(), match_case: flag(args, "match_case")?, whole_word: flag(args, "whole_word")?, regex: false })?;
    let mask = workspace_secrets(ctx.real_workspace())?;
    let mut hits = Vec::new();
    let requests = paths_of(&ctx.workspace, args)?;
    for path in folders_of(&ctx.workspace, args)? {
        let name = mask.mask(path.name());
        let ranges = matcher.matches(&name);
        if !ranges.is_empty() {
            hits.push(json!({"path": path.as_str(), "field": "folder", "line": 1, "snippet": snippet(&name, &ranges).0}));
        }
    }
    for path in requests {
        if hits.len() > limit || ctx.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            break;
        }
        // A file that cannot be read has nothing to show.
        let Ok(doc) = ctx.workspace.read_request(&path) else { continue };
        let mut whole = serde_json::to_value(&doc)?;
        // Whole texts first: a secret may run over several lines.
        mask_texts(&mut whole, &mask);
        let Ok(doc) = serde_json::from_value::<RequestDoc>(whole) else { continue };
        for (field, line, text) in lines(&path, &doc) {
            // Once more, for names and for what only stands together in a line.
            let text = mask.mask(&text);
            let ranges = matcher.matches(&text);
            if !ranges.is_empty() {
                hits.push(json!({"path": path.as_str(), "field": field.label().to_ascii_lowercase(), "line": line, "snippet": snippet(&text, &ranges).0}));
            }
        }
    }
    let more = hits.len() > limit;
    hits.truncate(limit);
    Ok(json!({"hits": hits, "more": more}))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: "search_requests",
        description: "Find a text in the saved requests: name, URL, params, headers, auth, body and docs, and in the names of folders. Plain text, no regular expression. Each hit has the request's `path`, the `field`, the line in it and a snippet; for a folder `field` is \"folder\" and `path` the folder's own: list_items shows the requests in it, which are no hits for its name. Folders come first; `more` says that there are others. Secret values appear as `{{name}}` and are not searched: search for the name.",
        parameters: || {
            object_schema(
                json!({
                    "text": {"type": "string"},
                    "path": {"type": "string", "description": "Only this folder or request; omit for the whole workspace"},
                    "match_case": {"type": "boolean", "description": "Default false"},
                    "whole_word": {"type": "boolean", "description": "Default false"},
                    "limit": {"type": "integer", "description": "Hits, default 50, at most 200"}
                }),
                &["text"],
            )
        },
        label: |args| format!("Search requests for {}", shown(args, "text")),
        run: search,
    }
}
