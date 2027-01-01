//! The colours the user gave folders and collections in the tree: `<data dir>/folder-colors.json`, workspace folder ->
//! item path -> name of the colour. Kept outside the workspace, so that a colour is never a change in git. It only
//! tints an icon. The user sets it in the tree, agents with `save_folder_settings` and `save_requests`; no command line
//! option or workspace file does.

use crate::app_paths::write_file_atomic;
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::trusted_collection_store::root_key;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What a folder can be coloured with, as it is stored and as the menu of the tree shows it.
pub const FOLDER_COLOR_NAMES: [&str; 6] = ["Red", "Yellow", "Green", "Blue", "Purple", "Pink"];

type AllColors = BTreeMap<String, BTreeMap<String, String>>;

/// One change at a time: each reads the whole file and writes it back.
static WRITING: Mutex<()> = Mutex::new(());

/// The colours of one workspace.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderColors(BTreeMap<String, String>);

fn file_of(data_dir: &Path) -> PathBuf {
    data_dir.join("folder-colors.json")
}

/// A missing or damaged file only means that no folder has a colour. One that cannot be read just now is an error, so
/// that a change does not write over what it holds.
fn read(data_dir: &Path) -> Result<AllColors> {
    match std::fs::read(file_of(data_dir)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(AllColors::default()),
        Err(error) => Err(error).context("cannot read the folder colours"),
    }
}

/// `change` tells whether there is anything to write.
fn edit(ws: &Workspace, change: impl FnOnce(&mut BTreeMap<String, String>) -> bool) -> Result<()> {
    let _one_at_a_time = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let (key, mut all) = (root_key(ws)?, read(ws.data_dir())?);
    let mut colors = all.remove(&key).unwrap_or_default();
    if !change(&mut colors) {
        return Ok(());
    }
    if !colors.is_empty() {
        all.insert(key, colors);
    }
    std::fs::create_dir_all(ws.data_dir()).context("cannot create the app data folder")?;
    write_file_atomic(&file_of(ws.data_dir()), &serde_json::to_vec_pretty(&all)?).context("cannot save the folder colour")
}

impl FolderColors {
    pub fn load(ws: &Workspace) -> Self {
        Self(root_key(ws).and_then(|key| Ok(read(ws.data_dir())?.remove(&key))).ok().flatten().unwrap_or_default())
    }

    /// Name of the colour of this folder; one it does not have itself is not taken from its parents.
    pub fn of(&self, folder: &ItemPath) -> Option<&str> {
        self.0.get(&fold(folder.as_str())).map(String::as_str)
    }
}

/// The colour an agent names, in any case.
pub(crate) fn known_color(name: &str) -> Result<&'static str> {
    let known = FOLDER_COLOR_NAMES.into_iter().find(|known| known.eq_ignore_ascii_case(name.trim()));
    known.ok_or_else(|| anyhow!("\"color\" must be one of {}, or null for none", FOLDER_COLOR_NAMES.join(", ")))
}

/// The colour in the `color` of a tool's arguments; `null` takes it away.
pub(crate) fn color_argument(value: &serde_json::Value) -> Result<Option<&'static str>> {
    if value.is_null() { Ok(None) } else { known_color(value.as_str().unwrap_or_default()).map(Some) }
}

/// The review copy of the chat starts with the colours of the workspace it is made from.
pub(crate) fn copy_colors(from: &Workspace, to: &Workspace) -> Result<()> {
    let known = FolderColors::load(from).0;
    if known.is_empty() {
        return Ok(());
    }
    edit(to, |colors| {
        *colors = known;
        true
    })
}

/// `None` takes the colour away. Every open tree of the workspace shows it with its next look for changes.
pub fn set_folder_color(ws: &Workspace, folder: &ItemPath, color: Option<&str>) -> Result<()> {
    let key = fold(folder.as_str());
    edit(ws, |colors| {
        match color {
            Some(color) => colors.insert(key, color.to_string()),
            None => colors.remove(&key),
        };
        true
    })?;
    bump_change_counter();
    Ok(())
}

/// Whether `key` is `folder` or something in it.
fn is_within(key: &str, folder: &str) -> bool {
    key.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A folder that is renamed, moved, put in the trash or taken out of it keeps its colour, and so do the folders in it.
/// What the file still says about the new place is of a folder that is gone. Best effort: the folder itself has moved.
pub(crate) fn follow_folder(ws: &Workspace, from: &str, to: &str) {
    let (from, to) = (fold(from), fold(to));
    if from == to {
        return;
    }
    keep_going(edit(ws, |colors| {
        let (moved, mut others): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(colors).into_iter().partition(|(key, _)| is_within(key, &from));
        let before = others.len();
        others.retain(|key, _| !is_within(key, &to));
        let changed = !moved.is_empty() || others.len() != before;
        others.extend(moved.into_iter().map(|(key, color)| (format!("{to}{}", &key[from.len()..]), color)));
        *colors = others;
        changed
    }));
}

/// Folders deleted for good: a new one with the same name starts without a colour.
pub(crate) fn forget_folders(ws: &Workspace, folders: &[String]) {
    let folders: Vec<_> = folders.iter().map(|folder| fold(folder)).collect();
    keep_going(edit(ws, |colors| {
        let before = colors.len();
        colors.retain(|key, _| !folders.iter().any(|folder| is_within(key, folder)));
        colors.len() != before
    }));
}

fn keep_going(result: Result<()>) {
    if let Err(error) = result {
        crate::error_log::note_error("couldn't keep the folder colour", error.as_ref());
    }
}
