//! One folder of the workspace as the tree shows it: which entries are items, and in what order.

use crate::dashboard_panel_store::{DASHBOARDS_DIR, PANEL_SUFFIX};
use crate::item_path::ItemPath;
use crate::response_examples_store::is_examples_dir;
use crate::scheduled_check_store::CHECKS_FILE;
use crate::websocket_request::WEBSOCKET_SUFFIX;
use crate::workspace_order::{ORDER_FILE, read_order, same_name};
use crate::workspace_store::{ENVIRONMENTS_DIR, REQUEST_SUFFIX, TRASH_DIR, hidden_from_tree};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub(crate) struct Child {
    pub path: ItemPath,
    pub is_dir: bool,
    pub file: PathBuf,
}

/// The items directly inside `dir`, in tree order. Links and junctions are neither files nor
/// folders here, so the walk stays inside the root.
pub(crate) fn list_children(dir: &Path, parent: Option<&ItemPath>) -> Result<Vec<Child>> {
    let context = || format!("couldn't read folder {}", dir.display());
    let order: Vec<String> = read_order(dir).iter().map(|name| name.to_lowercase()).collect();
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(context)? {
        let entry = entry.with_context(context)?;
        let kind = entry.file_type().with_context(context)?;
        let Ok(file_name) = entry.file_name().into_string() else { continue };
        let name = if kind.is_dir() {
            file_name.as_str()
        } else if let Some(stem) = file_name.strip_suffix(REQUEST_SUFFIX).or_else(|| file_name.strip_suffix(WEBSOCKET_SUFFIX)).filter(|_| kind.is_file()) {
            stem
        } else {
            continue;
        };
        let reserved_dir = |top: &str| name.eq_ignore_ascii_case(top);
        if kind.is_dir() && parent.is_none() && (reserved_dir(ENVIRONMENTS_DIR) || reserved_dir(TRASH_DIR)) {
            continue;
        }
        if kind.is_dir() && is_examples_dir(&entry.path()) {
            continue;
        }
        if name.eq_ignore_ascii_case(ORDER_FILE) {
            continue;
        }
        let path = match parent {
            Some(parent) => parent.join(name),
            None => ItemPath::parse(name),
        };
        // A name that parsing would change (outer spaces) could not be opened again: skip it.
        let Some(path) = path.ok().filter(|path| path.name() == name) else { continue };
        let lower = name.to_lowercase();
        let rank = order.iter().position(|n| *n == lower).unwrap_or(order.len());
        entries.push(((rank, !kind.is_dir(), lower, name.to_string()), Child { path, is_dir: kind.is_dir(), file: entry.path() }));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries.into_iter().map(|(_, child)| child).collect())
}

/// Names of the items directly inside `dir` as `tree()` shows them; a request and a folder may share one.
pub(crate) fn child_names(dir: &Path, parent: Option<&ItemPath>) -> Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for child in list_children(dir, parent)? {
        let name = child.path.name();
        if !(child.is_dir && hidden_from_tree(&child.file, &child.path)) && !names.iter().any(|known| same_name(known, name)) {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// `<collection>/environments` with environment files belongs to the environment store, and
/// `<collection>/dashboards` with panel or check files to the dashboard stores.
pub(crate) fn holds_app_files(folder: &Path, path: &ItemPath) -> bool {
    let holds = |wanted: &dyn Fn(&str) -> bool| {
        std::fs::read_dir(folder).is_ok_and(|entries| entries.flatten().any(|e| wanted(&e.file_name().to_string_lossy().to_ascii_lowercase())))
    };
    if path.parts().count() != 2 {
        false
    } else if path.name().eq_ignore_ascii_case(ENVIRONMENTS_DIR) {
        holds(&|name| name.ends_with(".env.json"))
    } else if path.name().eq_ignore_ascii_case(DASHBOARDS_DIR) {
        holds(&|name| name.ends_with(PANEL_SUFFIX) || name == CHECKS_FILE)
    } else {
        false
    }
}

impl crate::workspace_store::Workspace {
    /// The collections: every folder at the top of the tree, in its order, without looking into them.
    pub(crate) fn collection_paths(&self) -> Result<Vec<ItemPath>> {
        Ok(list_children(self.root(), None)?.into_iter().filter(|child| child.is_dir).map(|child| child.path).collect())
    }

    /// Every request (not the WebSockets) of the tree in display order, without reading the files.
    pub fn request_paths(&self) -> Result<Vec<ItemPath>> {
        self.walk_requests(self.root(), None, false)
    }

    /// The same for one folder and everything below it.
    pub(crate) fn request_paths_in(&self, folder: &ItemPath) -> Result<Vec<ItemPath>> {
        self.walk_requests(&self.folder(folder)?, Some(folder), false)
    }

    /// The WebSockets of one folder and everything below it.
    pub(crate) fn websocket_paths_in(&self, folder: &ItemPath) -> Result<Vec<ItemPath>> {
        self.walk_requests(&self.folder(folder)?, Some(folder), true)
    }

    /// `folder` and every folder below it, outermost first.
    pub(crate) fn folder_paths(&self, folder: &ItemPath) -> Result<Vec<ItemPath>> {
        let (mut found, mut next) = (vec![folder.clone()], 0);
        while let Some(parent) = found.get(next).cloned() {
            found.extend(list_children(&self.folder(&parent)?, Some(&parent))?.into_iter().filter(|child| child.is_dir).map(|child| child.path));
            next += 1;
        }
        Ok(found)
    }

    fn walk_requests(&self, dir: &Path, parent: Option<&ItemPath>, websockets: bool) -> Result<Vec<ItemPath>> {
        fn walk(dir: &Path, parent: Option<&ItemPath>, websockets: bool, out: &mut Vec<ItemPath>) -> Result<()> {
            for Child { path, is_dir, file } in list_children(dir, parent)? {
                if is_dir {
                    walk(&file, Some(&path), websockets, out)?;
                } else if file.to_string_lossy().ends_with(WEBSOCKET_SUFFIX) == websockets {
                    out.push(path);
                }
            }
            Ok(())
        }
        let mut out = Vec::new();
        walk(dir, parent, websockets, &mut out)?;
        Ok(out)
    }
}
