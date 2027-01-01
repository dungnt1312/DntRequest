//! The manual order of a folder: `order.json`, an array of child names. Listed children come
//! first in that order, the rest follow (folders first, then names). A folder with an order gets each new
//! child at its end; one without keeps going by names. Missing, unreadable or stale content is never an
//! error: it only changes the order.

use crate::app_paths::write_file_atomic;
use crate::item_path::ItemPath;
pub(crate) use crate::name_match::same_name;
use crate::workspace_listing::child_names;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

pub(crate) const ORDER_FILE: &str = "order.json";

pub(crate) fn read_order(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(ORDER_FILE)).unwrap_or_default();
    serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default()
}

pub(crate) fn write_order(dir: &Path, names: &[String]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(names)?;
    write_file_atomic(&dir.join(ORDER_FILE), text.as_bytes())
}

fn dir_of(ws: &Workspace, parent: Option<&ItemPath>) -> Result<PathBuf> {
    let Some(parent) = parent else { return Ok(ws.root().to_path_buf()) };
    let dir = ws.folder(parent)?;
    ensure!(dir.is_dir(), "folder not found: {parent}");
    Ok(dir)
}

/// `order.json` as it stands there.
pub(crate) fn read_order_text(ws: &Workspace, parent: Option<&ItemPath>) -> Option<String> {
    std::fs::read_to_string(dir_of(ws, parent).ok()?.join(ORDER_FILE)).ok()
}

/// Every item of the folder once `names` are the first ones. Fails when one of them is not there.
pub(crate) fn order_after(ws: &Workspace, parent: Option<&ItemPath>, names: &[String]) -> Result<Vec<String>> {
    let shown = child_names(&dir_of(ws, parent)?, parent)?;
    let of = |name: &String| shown.iter().find(|known| same_name(known, name)).cloned();
    let unknown: Vec<&str> = names.iter().filter(|name| of(name).is_none()).map(String::as_str).collect();
    let place = parent.map_or("the workspace", ItemPath::as_str);
    ensure!(unknown.is_empty(), "not directly in {place}: {}", unknown.join(", "));
    let first: Vec<String> = names.iter().filter_map(of).collect();
    let rest = shown.iter().filter(|name| !first.contains(name)).cloned().collect();
    Ok([first, rest].concat())
}

/// Writes the order; `None` = there was no file.
pub(crate) fn put_order(ws: &Workspace, parent: Option<&ItemPath>, text: Option<&str>) -> Result<()> {
    let file = dir_of(ws, parent)?.join(ORDER_FILE);
    let done = match text {
        Some(text) => write_file_atomic(&file, text.as_bytes()),
        None if file.exists() => std::fs::remove_file(&file),
        None => Ok(()),
    };
    done.context("couldn't save the order")?;
    bump_change_counter();
    Ok(())
}

/// Whether the items of `order` that are still there stand in that order; others may have come in between.
pub(crate) fn is_still_ordered(ws: &Workspace, parent: Option<&ItemPath>, order: &[String]) -> bool {
    let Ok(shown) = dir_of(ws, parent).and_then(|dir| child_names(&dir, parent)) else { return false };
    let known = shown.iter().filter(|name| order.contains(name));
    known.eq(order.iter().filter(|name| shown.contains(name)))
}

/// A request and a folder may share a name, and with it one entry of the order.
fn child_exists(dir: &Path, name: &str) -> bool {
    dir.join(name).is_dir() || dir.join(format!("{name}{}", crate::workspace_store::REQUEST_SUFFIX)).is_file()
}

/// Saves a changed order. A failure is ignored on purpose: the delete or rename that led here has
/// already happened, and reporting it as failed over a cosmetic file would mislead the caller.
fn update(dir: &Path, change: impl FnOnce(&mut Vec<String>)) {
    let old = read_order(dir);
    let mut names = old.clone();
    change(&mut names);
    if names != old {
        let _ = write_order(dir, &names);
    }
}

/// After a child left `dir`.
pub(crate) fn forget_child(dir: &Path, name: &str) {
    if !child_exists(dir, name) {
        update(dir, |names| names.retain(|n| !same_name(n, name)));
    }
}

/// After a child of `dir` was renamed: the new name takes the old position.
pub(crate) fn rename_child(dir: &Path, old: &str, new: &str) {
    let case_only = same_name(old, new);
    let keep_old = !case_only && child_exists(dir, old);
    update(dir, |names| {
        if !case_only {
            names.retain(|n| !same_name(n, new));
        }
        if let Some(at) = names.iter().position(|n| same_name(n, old)) {
            if keep_old {
                names.insert(at + 1, new.to_string());
            } else {
                names[at] = new.to_string();
            }
        }
    });
}

impl Workspace {
    /// `path`, or the outermost folder above it that is not there yet: what appears in the tree once `path` is made.
    /// Asked before, for `place_last` afterwards.
    pub(crate) fn first_new_part(&self, path: &ItemPath) -> Option<ItemPath> {
        let mut new = (!self.exists(path)).then(|| path.clone());
        let mut above = path.parent();
        while let Some(folder) = above.filter(|folder| !self.folder(folder).is_ok_and(|dir| dir.is_dir())) {
            above = folder.parent();
            new = Some(folder);
        }
        new
    }

    /// An item that has just arrived goes last where there is an order, behind the children it does not name, which are
    /// written down for that. A failure is ignored, see `update`.
    pub(crate) fn place_last(&self, new: Option<ItemPath>) {
        let Some(new) = new else { return };
        let parent = new.parent();
        let Ok(dir) = parent.as_ref().map_or_else(|| Ok(self.root().to_path_buf()), |parent| self.folder(parent)) else { return };
        if read_order(&dir).is_empty() {
            return;
        }
        if let Ok(shown) = child_names(&dir, parent.as_ref()) {
            update(&dir, |names| {
                *names = shown.into_iter().filter(|name| !same_name(name, new.name())).collect();
                names.push(new.name().to_string());
            });
        }
    }
}
