//! `<collection>/collection.json`: the collection's id (which names its trusted store), its
//! default environment and what its requests inherit. Nothing here grants access; see `trusted_collection_store`.

use crate::app_paths::write_file_atomic;
use crate::folder_settings::FolderSettings;
use crate::item_path::ItemPath;
use crate::name_match::on_disk_name;
use crate::workspace_store::{ENVIRONMENTS_DIR, Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

pub(crate) const SETTINGS_FILE: &str = "collection.json";
const ID_BYTES: usize = 16;

/// Two first sends must not create two different ids for one collection.
static CREATE: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectionSettings {
    pub id: String,
    pub default_environment: Option<String>,
    /// Base URL, auth, headers and variables of the whole collection, beside the other fields.
    #[serde(flatten)]
    pub shared: FolderSettings,
}

/// The id becomes a file name in the vault folder, so only the generated shape is accepted.
pub(crate) fn is_valid_id(id: &str) -> bool {
    id.len() == ID_BYTES * 2 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parse(text: &str) -> serde_json::Result<CollectionSettings> {
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
}

impl Workspace {
    /// The name of an existing collection (one top-level folder), spelled as on disk.
    pub(crate) fn collection_name(&self, collection: &str) -> Result<String> {
        let path = ItemPath::parse(collection)?;
        ensure!(
            path.parent().is_none() && !path.as_str().eq_ignore_ascii_case(ENVIRONMENTS_DIR),
            "not a collection name: {collection}"
        );
        // Refuses the other reserved names.
        self.folder(&path)?;
        let found = on_disk_name(self.root(), path.as_str()).with_context(|| format!("cannot look up collection {collection}"))?;
        found.filter(|name| self.root().join(name).is_dir()).with_context(|| format!("collection not found: {collection}"))
    }

    /// Folder of an existing collection.
    pub(crate) fn collection_dir(&self, collection: &str) -> Result<PathBuf> {
        Ok(self.root().join(self.collection_name(collection)?))
    }
}

impl CollectionSettings {
    pub(crate) fn new_id() -> Result<String> {
        let mut bytes = [0u8; ID_BYTES];
        getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("cannot generate a collection id: {e}"))?;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// The valid id written in `folder`, if any.
    pub(crate) fn read_id(folder: &Path) -> Option<String> {
        let text = std::fs::read_to_string(folder.join(SETTINGS_FILE)).ok()?;
        Some(parse(&text).ok()?.id).filter(|id| is_valid_id(id))
    }

    /// Reads the settings; a collection without a file (or without an id) gets one written.
    /// A file that cannot be parsed is an error: replacing its id would orphan the secrets.
    pub fn load_or_create(workspace: &Workspace, collection: &str) -> Result<Self> {
        let file = workspace.collection_dir(collection)?.join(SETTINGS_FILE);
        let context = || format!("cannot read {SETTINGS_FILE} of {collection}");
        let _guard = CREATE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = match std::fs::read_to_string(&file) {
            Ok(text) => parse(&text).with_context(context)?,
            Err(error) if error.kind() == ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error).with_context(context),
        };
        if settings.id.is_empty() {
            settings.id = Self::new_id()?;
            settings.save(workspace, collection)?;
        }
        ensure!(is_valid_id(&settings.id), "invalid id in {SETTINGS_FILE} of {collection}");
        Ok(settings)
    }

    /// Changes the settings as they are on disk now, so other writers' fields are kept.
    pub fn update(workspace: &Workspace, collection: &str, edit: impl FnOnce(&mut Self)) -> Result<()> {
        static UPDATE: Mutex<()> = Mutex::new(());
        let _guard = UPDATE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = Self::load_or_create(workspace, collection)?;
        edit(&mut settings);
        settings.save(workspace, collection)
    }

    pub fn save(&self, workspace: &Workspace, collection: &str) -> Result<()> {
        ensure!(is_valid_id(&self.id), "invalid collection id");
        let file = workspace.collection_dir(collection)?.join(SETTINGS_FILE);
        let text = serde_json::to_string_pretty(self)?;
        write_file_atomic(&file, text.as_bytes()).with_context(|| format!("cannot save {SETTINGS_FILE} of {collection}"))?;
        bump_change_counter();
        Ok(())
    }
}
