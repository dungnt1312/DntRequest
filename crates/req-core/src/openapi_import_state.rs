//! What the last OpenAPI import made, kept as `<collection>/openapi-import.json`: a re-import
//! compares the new file, this and the requests on disk to tell the user's edits from changes of
//! the API. It is a workspace file anyone may edit, so its paths are checked and it grants nothing.

use crate::app_paths::write_file_atomic;
use crate::dashboard_panel_store::collections;
use crate::folder_settings::FolderSettings;
use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;

pub(crate) const STATE_FILE: &str = "openapi-import.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ImportedOperation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    pub method: String,
    pub path: String,
    /// The request inside the collection, `folder/name`.
    pub item: String,
    /// As the file described it, before any edit by the user.
    pub generated: RequestDoc,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ImportState {
    pub title: String,
    /// (environment, base URL).
    pub servers: Vec<(String, String)>,
    pub shared: FolderSettings,
    pub operations: Vec<ImportedOperation>,
}

impl ImportState {
    /// `None` for a collection that did not come from an OpenAPI file.
    pub fn read(ws: &Workspace, collection: &str) -> Result<Option<Self>> {
        let file = ws.collection_dir(collection)?.join(STATE_FILE);
        match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).map(Some).with_context(|| format!("{STATE_FILE} of {collection} is damaged")),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("couldn't read {STATE_FILE} of {collection}")),
        }
    }

    pub fn write(&self, ws: &Workspace, collection: &str) -> Result<()> {
        let file = ws.collection_dir(collection)?.join(STATE_FILE);
        write_file_atomic(&file, serde_json::to_string_pretty(self)?.as_bytes()).with_context(|| format!("couldn't write {STATE_FILE} of {collection}"))
    }
}

impl ImportedOperation {
    /// Where the request is, when the path is a sound one inside `collection`.
    pub fn item_path(&self, collection: &ItemPath) -> Option<ItemPath> {
        collection.join(&self.item).ok()
    }

    pub fn is_same_as(&self, operation_id: Option<&str>, method: &str, path: &str) -> bool {
        (operation_id.is_some() && self.operation_id.as_deref() == operation_id) || (self.method == method && self.path == path)
    }
}

/// Collections that came from an API of this title, newest matches not guaranteed first.
pub(crate) fn collections_of_api(ws: &Workspace, title: &str) -> Result<Vec<String>> {
    let all = collections(ws)?;
    Ok(all.into_iter().filter(|name| ImportState::read(ws, name).ok().flatten().is_some_and(|state| state.title == title)).collect())
}
