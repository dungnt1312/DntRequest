//! One drafts file holds the unsaved tabs of every panel that shows the workspace. Each entry names its panel,
//! and a panel only ever replaces its own entries. The app touches the file from its UI thread only.

use crate::draft_auth_seal::{is_open, seal, unseal};
use crate::draft_store::{Draft, DraftStore};
use crate::editor_panel_id::EditorPanelId;
use anyhow::{Result, ensure};
use serde_json::{Value, json};

/// Field of a stored draft; missing in files of older versions and once a panel has left the workspace.
const PANEL: &str = "panel";

/// What `claim` found.
#[derive(Debug, Default)]
pub struct RestoredDrafts {
    pub drafts: Vec<Draft>,
    /// Drafts whose auth fields could not be decrypted and came back empty.
    pub lost_credentials: usize,
}

fn owner(entry: &Value) -> Option<EditorPanelId> {
    serde_json::from_value(entry[PANEL].clone()).ok()
}

impl DraftStore {
    /// This panel's drafts plus those that no panel of `open` owns, which become this panel's in the file at once.
    /// `open`: the panels that show this workspace now.
    pub fn claim(&self, panel: EditorPanelId, open: &[EditorPanelId]) -> Result<RestoredDrafts> {
        let mut entries = self.entries()?;
        let mut restored = RestoredDrafts::default();
        let mut changed = false;
        let read = entries.iter_mut().try_for_each(|entry| {
            ensure!(entry.is_object(), "an entry is not a draft");
            // Written by an older version, in the clear.
            let in_clear = is_open(entry);
            let is_mine = owner(entry).is_none_or(|owner| owner == panel || !open.contains(&owner));
            if is_mine {
                let mut draft = entry.clone();
                restored.lost_credentials += usize::from(!unseal(&mut draft));
                draft[PANEL] = json!(panel);
                restored.drafts.push(serde_json::from_value(draft)?);
                changed |= owner(entry) != Some(panel);
                entry[PANEL] = json!(panel);
            }
            changed |= in_clear;
            seal(entry)
        });
        if let Err(err) = read {
            return Err(self.set_aside(&err));
        }
        if changed {
            self.write_entries(&entries)?;
        }
        Ok(restored)
    }

    /// Replaces only this panel's entries. The others pass through as stored, still encrypted.
    pub fn save_panel(&self, panel: EditorPanelId, drafts: &[Draft]) -> Result<()> {
        let mine = drafts.iter().map(|draft| {
            let mut entry = serde_json::to_value(draft)?;
            entry[PANEL] = json!(panel);
            seal(&mut entry)?;
            Ok(entry)
        });
        let mine = mine.collect::<Result<Vec<Value>>>()?;
        let mut entries = self.entries()?;
        entries.retain(|entry| owner(entry) != Some(panel));
        entries.extend(mine);
        self.write_entries(&entries)
    }

    /// The panel leaves the workspace: its drafts wait for the next panel that opens it.
    pub fn release(&self, panel: EditorPanelId) -> Result<()> {
        let mut entries = self.entries()?;
        let mine: Vec<_> = entries.iter_mut().filter(|entry| owner(entry) == Some(panel)).collect();
        if mine.is_empty() {
            return Ok(());
        }
        mine.into_iter().for_each(|entry| entry[PANEL] = Value::Null);
        self.write_entries(&entries)
    }
}