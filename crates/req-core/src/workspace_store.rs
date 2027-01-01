//! The workspace folder on disk: top-level folders are collections, each request is one
//! `<item path>.req.json` file. Read, write, rename, delete and list them as a tree. No cache: the
//! files are the truth, and `change_counter` tells the UI when to re-read.

use crate::agent_approval_defaults::move_revoked;
use crate::app_paths::{app_data_dir, write_file_atomic};
use crate::folder_colors::{follow_folder, forget_folders};
use crate::graphql_schema::{delete_schema, move_schema};
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_entry};
use crate::workspace_listing::{Child, holds_app_files, list_children};
use crate::request_model::RequestDoc;
use crate::response_examples_store::{examples_dir_of, is_examples_dir};
use crate::trusted_collection_binding::{bound_id, rebind_collection, remove_store};
use crate::websocket_request::{WEBSOCKET_METHOD, WEBSOCKET_SUFFIX};
use crate::workspace_order::{ORDER_FILE, forget_child, rename_child, same_name};
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const REQUEST_SUFFIX: &str = ".req.json";
/// Top-level folder owned by the environment store; never an item of the tree.
pub(crate) const ENVIRONMENTS_DIR: &str = "environments";
/// Top-level folder of deleted items (`workspace_trash`); never an item of the tree.
pub(crate) const TRASH_DIR: &str = ".trash";

static CHANGES: AtomicU64 = AtomicU64::new(0);

/// Grows after every successful change made through the stores; the UI polls it.
pub fn change_counter() -> u64 {
    CHANGES.load(Ordering::SeqCst)
}

pub(crate) fn bump_change_counter() {
    CHANGES.fetch_add(1, Ordering::SeqCst);
}

/// The workspace is another one now: whoever compares `change_counter` reads again.
pub fn note_external_change() {
    bump_change_counter();
}

#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
    /// Where the trusted stores of the collections live.
    data_dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TreeNode {
    Folder { path: ItemPath, children: Vec<TreeNode> },
    /// Also a saved WebSocket, whose method is `WS`.
    Request { path: ItemPath, method: String },
}

impl Workspace {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        std::fs::create_dir_all(&root).with_context(|| format!("couldn't create folder {}", root.display()))?;
        Ok(Self { root, data_dir: app_data_dir() })
    }

    /// Replaces the app data folder (tests, tools run against another profile).
    pub fn with_data_dir(mut self, data_dir: impl Into<PathBuf>) -> Self {
        self.data_dir = data_dir.into();
        self
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The manual order of `order.json`; unlisted items follow, folders first, then by name.
    pub fn tree(&self) -> Result<Vec<TreeNode>> {
        read_folder(&self.root, None)
    }

    pub fn read_request(&self, path: &ItemPath) -> Result<RequestDoc> {
        let file = self.request_file(path)?;
        read_request_file(&file).with_context(|| format!("couldn't read request {path}"))
    }

    pub fn write_request(&self, path: &ItemPath, doc: &RequestDoc) -> Result<()> {
        ensure!(!self.websocket_file(path)?.is_file(), "there is a WebSocket at {path}");
        let file = self.request_file(path)?;
        let text = serde_json::to_string_pretty(doc)?;
        let new = self.first_new_part(path);
        create_parent(&file)
            .and_then(|()| write_file_atomic(&file, text.as_bytes()))
            .with_context(|| format!("couldn't write request {path}"))?;
        self.place_last(new);
        bump_change_counter();
        Ok(())
    }

    pub fn create_folder(&self, path: &ItemPath) -> Result<()> {
        let folder = self.folder(path)?;
        let new = self.first_new_part(path);
        std::fs::create_dir_all(folder).with_context(|| format!("couldn't create folder {path}"))?;
        self.place_last(new);
        bump_change_counter();
        Ok(())
    }

    /// Permanently deletes (`workspace_trash::move_to_trash` can be undone) the request at `path`; when there is none, the folder with everything in it.
    pub fn delete(&self, path: &ItemPath) -> Result<()> {
        let (file, folder) = (self.item_file(path)?, self.folder(path)?);
        ensure!(file.is_file() || !holds_app_files(&folder, path), "{path} holds app files of its collection");
        let parent = folder.parent().map(Path::to_path_buf);
        let store = (!file.is_file() && path.parent().is_none()).then(|| bound_id(self, &folder, path.as_str())).flatten();
        let examples = examples_dir_of(&folder);
        let is_request = file.is_file();
        let removed = if is_request {
            if is_examples_dir(&examples) {
                std::fs::remove_dir_all(&examples).with_context(|| format!("couldn't delete the examples of {path}"))?;
            }
            let removed = std::fs::remove_file(file);
            if removed.is_ok() {
                delete_schema(&folder);
            }
            removed
        } else if folder.is_dir() {
            std::fs::remove_dir_all(folder)
        } else {
            bail!("request or folder not found: {path}");
        };
        removed.with_context(|| format!("couldn't delete {path}"))?;
        if !is_request {
            forget_folders(self, &[path.to_string()]);
        }
        if let Some(id) = store {
            // The folder is gone; a store that cannot be removed is an unreachable leftover.
            let _ = remove_store(self, path.as_str(), &id);
        }
        if let Some(parent) = parent {
            forget_child(&parent, path.name());
        }
        bump_change_counter();
        Ok(())
    }

    /// Renames or moves a request (preferred when both exist) or a folder.
    pub fn rename(&self, from: &ItemPath, to: &ItemPath) -> Result<()> {
        let (from_file, from_folder) = (self.item_file(from)?, self.folder(from)?);
        let (to_file, to_folder) = (if self.is_websocket(from) { self.websocket_file(to)? } else { self.request_file(to)? }, self.folder(to)?);
        let is_request = from_file.is_file();
        ensure!(is_request || !holds_app_files(&from_folder, from), "{from} holds app files of its collection");
        ensure!(is_request || from_folder.is_dir(), "request or folder not found: {from}");
        // Windows names ignore case, so `login` -> `Login` finds itself as the target.
        let (old, new) = (fold(from.as_str()), fold(to.as_str()));
        let one_entry = if is_request { same_entry(&from_file, &to_file) } else { same_entry(&from_folder, &to_folder) };
        let case_only = cfg!(windows) && from != to && one_entry;
        ensure!(case_only || !self.exists(to), "already exists: {to}");
        ensure!(is_request || !new.starts_with(&format!("{old}/")), "can't move folder {from} into itself");
        // Asked before the request moves: the folder is recognised by the file beside it.
        let examples = Some(examples_dir_of(&from_folder)).filter(|dir| is_request && is_examples_dir(dir));
        let new_examples = examples_dir_of(&to_folder);
        ensure!(examples.is_none() || case_only || !new_examples.exists(), "already exists: the examples folder of {to}");
        let items = (from_folder.clone(), to_folder.clone());
        let (source, target) = if is_request { (from_file, to_file) } else { (from_folder, to_folder) };
        let new = self.first_new_part(to);
        create_parent(&target)
            .and_then(|()| std::fs::rename(&source, &target))
            .with_context(|| format!("couldn't rename {from} to {to}"))?;
        if !is_request && from.parent().is_none() && to.parent().is_none()
            && let Err(error) = rebind_collection(self, from, to)
        {
            // Left renamed, the collection would lose its secrets: undo.
            std::fs::rename(&target, &source).with_context(|| format!("couldn't undo the rename of {from}"))?;
            return Err(error).with_context(|| format!("couldn't rename {from} to {to}"));
        }
        move_revoked(self, from, to, is_request).with_context(|| format!("{to} is renamed, but what you revoked there could not be kept"))?;
        if is_request {
            move_schema(&items.0, &items.1);
        } else {
            follow_folder(self, from.as_str(), to.as_str());
        }
        if let Some(examples) = examples {
            std::fs::rename(&examples, &new_examples).with_context(|| format!("{to} is renamed, but its examples were left behind"))?;
        }
        if let (Some(old_dir), Some(new_dir)) = (source.parent(), target.parent()) {
            if same_name(&old_dir.to_string_lossy(), &new_dir.to_string_lossy()) {
                rename_child(old_dir, from.name(), to.name());
            } else {
                forget_child(old_dir, from.name());
                self.place_last(new);
            }
        }
        bump_change_counter();
        Ok(())
    }

    pub fn exists(&self, path: &ItemPath) -> bool {
        matches!((self.item_file(path), self.folder(path)), (Ok(file), Ok(folder)) if file.is_file() || folder.is_dir())
    }

    pub(crate) fn folder(&self, path: &ItemPath) -> Result<PathBuf> {
        let top = path.collection();
        ensure!(!top.eq_ignore_ascii_case(ENVIRONMENTS_DIR), "\"{top}\" is a folder reserved for environments");
        ensure!(!top.eq_ignore_ascii_case(TRASH_DIR), "\"{top}\" is reserved for deleted items");
        ensure!(!path.parts().any(|part| part.eq_ignore_ascii_case(ORDER_FILE)), "\"{ORDER_FILE}\" is reserved for the folder order: {path}");
        Ok(path.parts().fold(self.root.clone(), |dir, part| dir.join(part)))
    }

    /// The file of the item at `path`: that of a WebSocket when there is one, else a request's.
    pub(crate) fn item_file(&self, path: &ItemPath) -> Result<PathBuf> {
        if self.is_websocket(path) { self.websocket_file(path) } else { self.request_file(path) }
    }

    pub(crate) fn request_file(&self, path: &ItemPath) -> Result<PathBuf> {
        // Appended, not `with_extension`: names such as `v1.2` keep their dots.
        let mut file = self.folder(path)?.into_os_string();
        file.push(REQUEST_SUFFIX);
        Ok(file.into())
    }
}

/// A collection's environments or dashboards folder is not part of the tree unless it also holds requests.
pub(crate) fn hidden_from_tree(folder: &Path, path: &ItemPath) -> bool {
    holds_app_files(folder, path) && read_folder(folder, Some(path)).is_ok_and(|children| children.is_empty())
}

fn create_parent(path: &Path) -> std::io::Result<()> {
    path.parent().map_or(Ok(()), std::fs::create_dir_all)
}

#[cfg(test)]
thread_local! {
    /// Request files this thread has read, for tests of what must not read them.
    pub(crate) static REQUEST_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn read_request_file(file: &Path) -> Result<RequestDoc> {
    #[cfg(test)]
    REQUEST_READS.set(REQUEST_READS.get() + 1);
    let text = std::fs::read_to_string(file)?;
    // Windows editors may save a byte order mark, which serde_json refuses.
    let doc: RequestDoc = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    // A file written by hand need not list the path variables of its URL.
    Ok(doc.with_path_variables_of_url())
}

fn read_folder(dir: &Path, parent: Option<&ItemPath>) -> Result<Vec<TreeNode>> {
    let mut nodes = Vec::new();
    for Child { path, is_dir, file } in list_children(dir, parent)? {
        if is_dir {
            let children = read_folder(&file, Some(&path))?;
            // A collection's environments or dashboards folder is hidden unless the user also keeps requests in it.
            if children.is_empty() && holds_app_files(&file, &path) {
                continue;
            }
            nodes.push(TreeNode::Folder { children, path });
        } else {
            let websocket = file.to_string_lossy().ends_with(WEBSOCKET_SUFFIX);
            let method = if websocket { WEBSOCKET_METHOD.to_string() } else { read_request_file(&file).map_or_else(|_| "?".into(), |doc| doc.method) };
            nodes.push(TreeNode::Request { path, method });
        }
    }
    Ok(nodes)
}
