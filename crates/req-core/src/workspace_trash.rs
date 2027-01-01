//! Deleting that can be undone: an item moves to `<workspace>/.trash/<unix ms>-<n>/<its path>`,
//! with `.trash/<unix ms>-<n>.json` recording where it came from. `.trash` is a reserved folder:
//! not part of the tree and not reachable through an `ItemPath`.

use crate::app_paths::{now_ms, write_file_atomic};
use crate::folder_colors::{follow_folder, forget_folders};
use crate::graphql_schema::move_schema;
use crate::item_path::ItemPath;
use crate::response_examples_store::{examples_dir_of, is_examples_dir};
use crate::trusted_collection_binding::{bound_id, rebind_collection, remove_store};
use crate::websocket_request::WEBSOCKET_SUFFIX;
use crate::workspace_order::forget_child;
use crate::workspace_store::{REQUEST_SUFFIX, TRASH_DIR, Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct TrashEntry {
    pub id: String,
    /// Where the item was, and where `restore` puts it back.
    pub path: ItemPath,
    pub is_folder: bool,
    pub deleted_at_ms: u64,
}

/// `<unix ms>-<n>`; anything else in `.trash` is not ours, and no other text reaches a file path.
pub(crate) fn parse_id(id: &str) -> Option<(u64, u64)> {
    let (ms, n) = id.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(ms) || !digits(n) {
        return None;
    }
    Some((ms.parse().ok()?, n.parse().ok()?))
}

/// The trash folder if there is one. A link or a file in its place is refused: the trash must
/// stay inside the workspace, above all for `prune_trash`.
pub(crate) fn trash_dir(ws: &Workspace) -> Result<Option<PathBuf>> {
    let dir = ws.root().join(TRASH_DIR);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => Ok(Some(dir)),
        Ok(_) => bail!("{} is not a plain folder", dir.display()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", dir.display())),
    }
}

/// The same, made when there is none.
pub(crate) fn made_trash_dir(ws: &Workspace) -> Result<PathBuf> {
    if let Some(dir) = trash_dir(ws)? {
        return Ok(dir);
    }
    let dir = ws.root().join(TRASH_DIR);
    std::fs::create_dir_all(&dir).context("cannot create the trash folder")?;
    Ok(dir)
}

/// The item itself inside an entry folder.
fn content_path(entry_dir: &Path, path: &ItemPath, is_folder: bool) -> PathBuf {
    let mut content = path.parts().fold(entry_dir.to_path_buf(), |dir, part| dir.join(part)).into_os_string();
    if is_folder {
        return content.into();
    }
    let mut websocket = content.clone();
    websocket.push(WEBSOCKET_SUFFIX);
    if Path::new(&websocket).is_file() {
        return websocket.into();
    }
    content.push(REQUEST_SUFFIX);
    content.into()
}

fn read_entry(trash: &Path, id: &str) -> Result<TrashEntry> {
    let (deleted_at_ms, _) = parse_id(id).ok_or_else(|| anyhow!("invalid trash id: {id}"))?;
    let text = std::fs::read_to_string(trash.join(format!("{id}.json"))).with_context(|| format!("no trash entry {id}"))?;
    let record: Value = serde_json::from_str(&text).with_context(|| format!("trash entry {id} is damaged"))?;
    let (Some(path), Some(is_folder)) = (record["path"].as_str(), record["is_folder"].as_bool()) else {
        bail!("trash entry {id} is damaged");
    };
    let path = ItemPath::parse(path)?;
    let content = content_path(&trash.join(id), &path, is_folder);
    ensure!(if is_folder { content.is_dir() } else { content.is_file() }, "trash entry {id} has no content");
    Ok(TrashEntry { id: id.to_string(), path, is_folder, deleted_at_ms })
}

/// Where the colours of a trashed folder are kept meanwhile; no item path begins like this.
fn colors_key(id: &str) -> String {
    format!("{TRASH_DIR}/{id}")
}

/// Creates a new, empty entry folder.
pub(crate) fn new_entry(trash: &Path) -> Result<(String, u64)> {
    let now = now_ms();
    for n in 0u64.. {
        let id = format!("{now}-{n}");
        match std::fs::create_dir(trash.join(&id)) {
            Ok(()) => return Ok((id, now)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error).context("cannot create a trash entry"),
        }
    }
    bail!("cannot create a trash entry")
}

/// Moves the request at `path`, or when there is none the folder with everything in it.
pub fn move_to_trash(ws: &Workspace, path: &ItemPath) -> Result<TrashEntry> {
    let websocket = ws.is_websocket(path);
    let (file, folder) = (ws.item_file(path)?, ws.folder(path)?);
    let (source, is_folder) = if file.is_file() {
        (file, false)
    } else if folder.is_dir() {
        (folder, true)
    } else {
        bail!("no request or folder found at {path}");
    };
    let trash = made_trash_dir(ws)?;
    let (id, deleted_at_ms) = new_entry(&trash)?;
    let (entry_dir, manifest) = (trash.join(&id), trash.join(format!("{id}.json")));
    let mut target = content_path(&entry_dir, path, is_folder);
    if websocket {
        // Nothing is there yet for `content_path` to recognise it by.
        target.set_file_name(format!("{}{WEBSOCKET_SUFFIX}", path.name()));
    }
    let examples = Some(examples_dir_of(&ws.folder(path)?)).filter(|dir| !is_folder && is_examples_dir(dir));
    let record = json!({"path": path.as_str(), "is_folder": is_folder}).to_string();
    let moved = write_file_atomic(&manifest, record.as_bytes())
        .and_then(|()| target.parent().map_or(Ok(()), std::fs::create_dir_all))
        .and_then(|()| std::fs::rename(&source, &target));
    if let Err(error) = moved {
        // The item did not move, so the entry holds only empty folders; leftovers are harmless.
        let _ = std::fs::remove_file(&manifest);
        let _ = std::fs::remove_dir_all(&entry_dir);
        return Err(error).with_context(|| format!("cannot move {path} to the trash"));
    }
    if is_folder {
        follow_folder(ws, path.as_str(), &colors_key(&id));
    } else {
        move_schema(&ws.folder(path)?, &path.parts().fold(entry_dir.clone(), |dir, part| dir.join(part)));
    }
    if let Some(examples) = examples {
        // Beside the trashed file, so restoring finds them.
        let kept = examples_dir_of(&path.parts().fold(entry_dir.clone(), |dir, part| dir.join(part)));
        std::fs::rename(&examples, kept).with_context(|| format!("{path} is in the trash, but its examples were left behind"))?;
    }
    if let Some(parent) = source.parent() {
        forget_child(parent, path.name());
    }
    bump_change_counter();
    Ok(TrashEntry { id, path: path.clone(), is_folder, deleted_at_ms })
}

/// The original path, or `name (restored)`, `name (restored 2)`... when something took it.
fn free_target(ws: &Workspace, path: &ItemPath, is_folder: bool, websocket: bool) -> Result<(ItemPath, PathBuf)> {
    let mut candidate = path.clone();
    for number in 1u32.. {
        let target = if is_folder { ws.folder(&candidate)? } else if websocket { ws.websocket_file(&candidate)? } else { ws.request_file(&candidate)? };
        let other = if websocket { ws.request_file(&candidate)? } else { ws.websocket_file(&candidate)? };
        if !target.exists() && (is_folder || !other.exists()) {
            return Ok((candidate, target));
        }
        let suffix = if number == 1 { "restored".to_string() } else { format!("restored {number}") };
        let name = format!("{} ({suffix})", path.name());
        candidate = match path.parent() {
            Some(parent) => parent.join(&name)?,
            None => ItemPath::parse(&name)?,
        };
    }
    bail!("no free name to restore {path}")
}

/// Puts a trashed item back and returns where it is now.
pub fn restore(ws: &Workspace, entry: &TrashEntry) -> Result<ItemPath> {
    let trash = trash_dir(ws)?.ok_or_else(|| anyhow!("no trash entry {}", entry.id))?;
    // The record on disk decides, not the fields the caller holds.
    let stored = read_entry(&trash, &entry.id)?;
    let entry_dir = trash.join(&stored.id);
    let content = content_path(&entry_dir, &stored.path, stored.is_folder);
    let websocket = !stored.is_folder && content.to_string_lossy().ends_with(WEBSOCKET_SUFFIX);
    let (path, target) = free_target(ws, &stored.path, stored.is_folder, websocket)?;
    let new = ws.first_new_part(&path);
    target
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::rename(&content, &target))
        .with_context(|| format!("cannot restore {}", stored.path))?;
    ws.place_last(new);
    let kept = examples_dir_of(&stored.path.parts().fold(entry_dir.clone(), |dir, part| dir.join(part)));
    if stored.is_folder {
        follow_folder(ws, &colors_key(&stored.id), path.as_str());
    } else {
        move_schema(&stored.path.parts().fold(entry_dir.clone(), |dir, part| dir.join(part)), &ws.folder(&path)?);
    }
    if !stored.is_folder && kept.is_dir() {
        let back = examples_dir_of(&ws.folder(&path)?);
        std::fs::rename(&kept, back).with_context(|| format!("restored as {path}, but its examples are still in the trash"))?;
    }
    // The item is back; what is left is an empty shell that `list_trash` skips and pruning removes.
    let _ = std::fs::remove_file(trash.join(format!("{}.json", stored.id)));
    let _ = std::fs::remove_dir_all(entry_dir);
    bump_change_counter();
    if stored.is_folder && stored.path.parent().is_none() && path != stored.path {
        rebind_collection(ws, &stored.path, &path).with_context(|| format!("restored as {path}, but its secrets were not re-attached"))?;
    }
    Ok(path)
}

pub(crate) fn trash_names(trash: &Path) -> Result<Vec<String>> {
    let context = || format!("cannot read {}", trash.display());
    let mut names = Vec::new();
    for entry in std::fs::read_dir(trash).with_context(context)? {
        names.extend(entry.with_context(context)?.file_name().into_string().ok());
    }
    Ok(names)
}

/// Everything that can be restored, newest first. Damaged entries are left out.
pub fn list_trash(ws: &Workspace) -> Result<Vec<TrashEntry>> {
    let Some(trash) = trash_dir(ws)? else { return Ok(Vec::new()) };
    let mut entries: Vec<TrashEntry> =
        trash_names(&trash)?.iter().filter_map(|name| name.strip_suffix(".json")).filter_map(|id| read_entry(&trash, id).ok()).collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(parse_id(&entry.id)));
    Ok(entries)
}

/// Deletes for good what has been in the trash for at least `older_than_ms`; returns how many.
pub fn prune_trash(ws: &Workspace, older_than_ms: u64) -> Result<usize> {
    let Some(trash) = trash_dir(ws)? else { return Ok(0) };
    let cutoff = now_ms().saturating_sub(older_than_ms);
    // Read while the entries still exist: the stores of collections that are about to go.
    let doomed = list_trash(ws)?.into_iter().filter(|e| e.is_folder && e.path.parent().is_none() && e.deleted_at_ms <= cutoff);
    let stores: Vec<_> = doomed.filter_map(|e| bound_id(ws, &content_path(&trash.join(&e.id), &e.path, true), e.path.as_str()).map(|id| (e.path, id))).collect();
    let mut pruned = std::collections::HashSet::new();
    for name in trash_names(&trash)? {
        let id = name.strip_suffix(".json").unwrap_or(&name);
        if parse_id(id).is_none_or(|(ms, _)| ms > cutoff) {
            continue;
        }
        let path = trash.join(&name);
        let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        removed.with_context(|| format!("cannot delete {}", path.display()))?;
        pruned.insert(id.to_string());
    }
    if !pruned.is_empty() {
        forget_folders(ws, &pruned.iter().map(|id| colors_key(id)).collect::<Vec<_>>());
    }
    for (path, id) in stores {
        remove_store(ws, path.as_str(), &id)?;
    }
    Ok(pruned.len())
}
