//! The trash for what is no item of the tree: a response example, a dashboard panel, a scheduled check. Like an item it goes
//! to `<workspace>/.trash/<id>/`, as `entry.json`, with what it was in `.trash/<id>.json`; `workspace_trash` lists and restores
//! items only, but prunes these with its own. Bringing one back brings no yes of the user back.

use crate::api_tool_item_guard::ensure_item_path;
use crate::app_paths::write_file_atomic;
use crate::chat_change::{Change, read_rel};
use crate::chat_change_capture::panel_rel;
use crate::dashboard_panel_store::{Panel, PanelRef};
use crate::item_path::ItemPath;
use crate::response_examples_store::{EXAMPLES_SUFFIX, ResponseExample, full_mask, planned_example};
use crate::scheduled_check_store::{ScheduledCheck, checks_rel, find_check, text_with_check};
use crate::workspace_store::Workspace;
use crate::workspace_trash::{made_trash_dir, new_entry, parse_id, trash_dir, trash_names};
use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const CONTENT: &str = "entry.json";

/// Where it was, and is put back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum EntryPlace {
    Example { path: String, name: String },
    Panel { collection: String, name: String },
    Check { path: String },
}

#[derive(Serialize, Deserialize)]
struct Record {
    entry: EntryPlace,
}

pub(crate) struct TrashedEntry {
    pub id: String,
    pub place: EntryPlace,
    pub deleted_at_ms: u64,
    text: String,
}

/// A copy for the trash, made before the entry is deleted. Returns its id.
pub(crate) fn keep_entry(ws: &Workspace, place: &EntryPlace, text: &str) -> Result<String> {
    let trash = made_trash_dir(ws)?;
    let (id, _) = new_entry(&trash)?;
    let record = serde_json::to_vec(&Record { entry: place.clone() })?;
    let written = write_file_atomic(&trash.join(&id).join(CONTENT), text.as_bytes()).and_then(|()| write_file_atomic(&trash.join(format!("{id}.json")), &record));
    if let Err(error) = written {
        drop_entry(ws, &id);
        return Err(error).context("cannot move this to the trash");
    }
    Ok(id)
}

/// Of an entry that was not deleted after all. Best effort: what is left is only listed.
pub(crate) fn drop_entry(ws: &Workspace, id: &str) {
    if let (Some(_), Ok(Some(trash))) = (parse_id(id), trash_dir(ws)) {
        let _ = std::fs::remove_file(trash.join(format!("{id}.json")));
        let _ = std::fs::remove_dir_all(trash.join(id));
    }
}

impl TrashedEntry {
    fn read(ws: &Workspace, id: &str) -> Option<Self> {
        let (deleted_at_ms, _) = parse_id(id)?;
        let trash = trash_dir(ws).ok()??;
        let record: Record = serde_json::from_str(&std::fs::read_to_string(trash.join(format!("{id}.json"))).ok()?).ok()?;
        let text = std::fs::read_to_string(trash.join(id).join(CONTENT)).ok()?;
        Some(Self { id: id.to_string(), place: record.entry, deleted_at_ms, text })
    }

    /// What a text of this kind says, however it is written.
    fn meaning(&self, text: &str) -> Option<Value> {
        let text = text.trim_start_matches('\u{feff}');
        match self.place {
            EntryPlace::Example { .. } => serde_json::to_value(serde_json::from_str::<ResponseExample>(text).ok()?).ok(),
            _ => serde_json::from_str(text).ok(),
        }
    }

    /// Restored, or the user has undone the delete. The copy stays for the case that this is undone too.
    fn is_there_again(&self, ws: &Workspace) -> bool {
        let now = match &self.place {
            EntryPlace::Example { path, name } => read_rel(ws, &format!("{path}{EXAMPLES_SUFFIX}/{name}.json")),
            EntryPlace::Panel { collection, name } => PanelRef::new(collection, name).ok().and_then(|id| read_rel(ws, &panel_rel(&id))),
            EntryPlace::Check { path } => ItemPath::parse(path).ok().and_then(|path| serde_json::to_string(&find_check(ws, &path)?).ok()),
        };
        now.is_some_and(|now| self.meaning(&now) == self.meaning(&self.text))
    }

    /// Deleted, brought back and deleted again: one of the copies is enough.
    fn is_copy_of(&self, other: &Self) -> bool {
        self.place == other.place && self.meaning(&self.text) == other.meaning(&other.text)
    }

    /// The change that brings it back. The record is a file of the workspace, so what it names is checked like an argument.
    pub fn restored(&self, ws: &Workspace) -> Result<Change> {
        const DAMAGED: &str = "this entry of the trash is damaged";
        match &self.place {
            EntryPlace::Example { path, name } => {
                let path = ItemPath::parse(path)?;
                ensure_item_path(&path)?;
                ensure!(ws.exists(&path), "{path} is not there any more, so its example cannot come back; restore the request first");
                let example = serde_json::from_str(&self.text).context(DAMAGED)?;
                // A secret may have come since that stands in it.
                let mask = full_mask(ws, &path, &ws.read_request(&path)?)?;
                let (rel, example) = planned_example(ws, &path, ResponseExample { label: name.clone(), ..example }, &mask)?;
                ensure!(read_rel(ws, &rel).is_none(), "{path} has another example \"{name}\" now");
                Ok(Change::File { rel, before: None, after: Some(serde_json::to_string_pretty(&example)?) })
            }
            EntryPlace::Panel { collection, name } => {
                let rel = panel_rel(&PanelRef::new(&ws.collection_name(collection)?, name)?);
                serde_json::from_str::<Panel>(self.text.trim_start_matches('\u{feff}')).context(DAMAGED)?;
                ensure!(read_rel(ws, &rel).is_none(), "{collection} has another panel \"{name}\" now");
                Ok(Change::File { rel, before: None, after: Some(self.text.clone()) })
            }
            EntryPlace::Check { path } => {
                let path = ItemPath::parse(path)?;
                ensure_item_path(&path)?;
                let check: ScheduledCheck = serde_json::from_str(&self.text).context(DAMAGED)?;
                ensure!(check.request == path.as_str(), DAMAGED);
                ensure!(ws.exists(&path), "{path} is not there any more, so its check cannot come back; restore it first");
                ensure!(find_check(ws, &path).is_none(), "{path} has another scheduled check now");
                let rel = checks_rel(path.collection());
                Ok(Change::File { before: read_rel(ws, &rel), after: Some(text_with_check(ws, check)?), rel })
            }
        }
    }
}

/// Those that can be restored, newest first. Damaged ones are left out.
pub(crate) fn trashed_entries(ws: &Workspace) -> Result<Vec<TrashedEntry>> {
    let Some(trash) = trash_dir(ws)? else { return Ok(Vec::new()) };
    let names = trash_names(&trash)?;
    let mut found: Vec<_> = names.iter().filter_map(|name| TrashedEntry::read(ws, name.strip_suffix(".json")?)).filter(|entry| !entry.is_there_again(ws)).collect();
    found.sort_by_key(|entry| std::cmp::Reverse(parse_id(&entry.id)));
    let mut kept: Vec<TrashedEntry> = Vec::new();
    for entry in found {
        if !kept.iter().any(|newer| entry.is_copy_of(newer)) {
            kept.push(entry);
        }
    }
    Ok(kept)
}

/// `None` = there is none with this id, though there may be an item.
pub(crate) fn trashed_entry(ws: &Workspace, id: &str) -> Result<Option<TrashedEntry>> {
    let Some(entry) = TrashedEntry::read(ws, id) else { return Ok(None) };
    if entry.is_there_again(ws) { Err(anyhow!("what has the id \"{id}\" in the trash is back already")) } else { Ok(Some(entry)) }
}
