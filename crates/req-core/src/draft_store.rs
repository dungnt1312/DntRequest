//! Unsaved tabs kept across restarts: `<app data>/drafts/<workspace>.json`. A draft holds what was
//! typed (`{{names}}`, never a resolved value); the auth fields are encrypted (`draft_auth_seal`).
//! Reading and writing them is done per panel: `draft_panel_entries`.

use crate::app_paths::write_file_atomic;
use crate::editor_panel_id::EditorPanelId;
use crate::request_model::RequestDoc;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub use crate::draft_panel_entries::RestoredDrafts;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    /// The panel whose tab it is; `None` = of no open panel.
    #[serde(default)]
    pub panel: Option<EditorPanelId>,
    /// Item path of the saved request the edits belong to; `None` = never saved.
    pub path: Option<String>,
    /// What the inputs held.
    pub doc: RequestDoc,
    /// The file's content when the edits were made, to notice that it changed since.
    #[serde(default)]
    pub base: Option<RequestDoc>,
    /// Place in the tab strip.
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub active: bool,
}

pub struct DraftStore {
    file: PathBuf,
}

/// FNV-1a: stable across runs and Rust versions, unlike the standard hasher.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

impl DraftStore {
    /// One file per workspace folder (Windows paths ignore case).
    pub fn new(data_dir: &Path, workspace_root: &Path) -> Self {
        let key = fnv(&workspace_root.to_string_lossy().to_lowercase());
        Self { file: data_dir.join("drafts").join(format!("{key:016x}.json")) }
    }

    /// The drafts as stored. An unreadable file is set aside (`.bad`) rather than overwritten by the next save.
    pub(crate) fn entries(&self) -> Result<Vec<Value>> {
        match std::fs::read(&self.file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|err| self.set_aside(&err.into())),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(err).context("cannot read the saved drafts"),
        }
    }

    pub(crate) fn set_aside(&self, err: &anyhow::Error) -> anyhow::Error {
        let aside = self.file.with_extension("bad");
        let _ = std::fs::rename(&self.file, &aside);
        anyhow!("the saved drafts are damaged (kept as {}): {err}", aside.display())
    }

    /// No drafts = no file.
    pub(crate) fn write_entries(&self, entries: &[Value]) -> Result<()> {
        if entries.is_empty() {
            return match std::fs::remove_file(&self.file) {
                Err(err) if err.kind() != ErrorKind::NotFound => Err(err).context("cannot remove the saved drafts"),
                _ => Ok(()),
            };
        }
        let bytes = serde_json::to_vec_pretty(entries)?;
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder).context("cannot create the drafts folder")?;
        }
        write_file_atomic(&self.file, &bytes).context("cannot save the drafts")
    }
}