//! Keeps trusted stores following their collection folder through the app's own rename, delete
//! and trash paths. A folder renamed or moved outside the app loses its binding by design.

use crate::collection_settings::CollectionSettings;
use crate::cookie_jar_store::remove_cookies;
use crate::item_path::ItemPath;
use crate::name_match::{same_entry, same_name};
use crate::secret_vault::{read_vault, remove_vault, update_vault};
use crate::trusted_collection_store::root_key;
use crate::workspace_store::Workspace;
use anyhow::Result;
use std::path::Path;

/// The id in `folder/collection.json`, only when its store belongs to the collection `name` of
/// this workspace. A copied id therefore never moves or deletes someone else's store.
pub(crate) fn bound_id(workspace: &Workspace, folder: &Path, name: &str) -> Option<String> {
    let id = CollectionSettings::read_id(folder)?;
    let data = read_vault(workspace.data_dir(), &id).ok()??;
    data.bound_to(&root_key(workspace).ok()?, name).then_some(id)
}

/// Whether the collection folder now at `name` uses `id`.
fn claimed(workspace: &Workspace, name: &str, id: &str) -> bool {
    CollectionSettings::read_id(&workspace.root().join(name)).is_some_and(|other| other == id)
}

/// Call after the collection folder `from` became the top-level folder `to`.
pub fn rebind_collection(workspace: &Workspace, from: &ItemPath, to: &ItemPath) -> Result<()> {
    let Some(id) = bound_id(workspace, &workspace.root().join(to.as_str()), from.as_str()) else { return Ok(()) };
    let same_folder = same_name(from.as_str(), to.as_str()) || same_entry(&workspace.root().join(from.as_str()), &workspace.root().join(to.as_str()));
    if !same_folder && claimed(workspace, from.as_str(), &id) {
        return Ok(());
    }
    update_vault(workspace.data_dir(), &id, |data| data.folder = to.as_str().to_string())
}

/// Removes the store of a collection whose folder is gone for good. `id` comes from `bound_id`,
/// taken before the folder was deleted.
pub(crate) fn remove_store(workspace: &Workspace, name: &str, id: &str) -> Result<()> {
    if claimed(workspace, name, id) {
        return Ok(());
    }
    remove_cookies(workspace.data_dir(), id)?;
    remove_vault(workspace.data_dir(), id)
}
