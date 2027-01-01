//! Settings > Storage > "Restore secrets": a backup, opened with its password and compared with the collections of the
//! open workspace (`secret_backup_row`), and the restore of those the user ticked. Only what is missing is filled in, and
//! only what the row showed: when something changed since, nothing of that collection is written and the user looks again.
//! A collection is found by its id, and the row says which folder has it: the tick is the yes to give the secrets to it.

use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::CollectionSettings;
use crate::cookie_jar_store::set_unreadable_cookies_aside;
use crate::secret_backup::Amounts;
use crate::secret_backup_contents::{BackedUpCollection, BackupContents};
use crate::secret_backup_file::{read_limited, unseal};
use crate::secret_backup_plan::shown;
pub use crate::secret_backup_row::BackupRow;
use crate::secret_backup_row::{missing_hosts, plans, values_in_files};
use crate::secret_vault::set_unreadable_vault_aside;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use std::sync::Arc;

/// Holds secret values, so it deliberately has no `Debug`.
pub struct SecretBackup {
    ws: Workspace,
    contents: Arc<BackupContents>,
    rows: Vec<BackupRow>,
}

#[derive(Default)]
pub struct RestoreResult {
    pub collections: usize,
    pub restored: Amounts,
    /// Secrets, commands and sign-ins that were here already.
    pub kept: usize,
    /// Folder and reason.
    pub failed: Vec<(String, String)>,
    /// Folders that are not as they were shown: see `SecretBackup::looked_at_again`.
    pub changed: Vec<String>,
}

impl RestoreResult {
    pub fn text(&self) -> String {
        let mut text = format!("Restored {}; kept {} that had a value here.", self.restored.text(), self.kept);
        if self.restored.commands > 0 {
            text += " A command does not run until you open it in the collection settings and save it.";
        }
        for folder in &self.changed {
            text += &format!(" Not restored: {folder} changed meanwhile, look again.");
        }
        for (folder, why) in &self.failed {
            text += &format!(" Not restored: {folder} ({why}).");
        }
        text
    }
}

impl SecretBackup {
    pub fn open(ws: &Workspace, file: &Path, password: &str) -> Result<Self> {
        let plain = unseal(&read_limited(file)?, password)?;
        // The parser message could quote a value, so it is dropped; the others name no value.
        let contents: BackupContents = serde_json::from_slice(&plain).map_err(|_| anyhow!("The content of this backup cannot be used by this version of DntRequest."))?;
        contents.check()?;
        let mut rows = Vec::new();
        for (index, collection) in contents.collections.iter().enumerate() {
            let mut folders = Vec::new();
            for path in ws.collection_paths()? {
                if CollectionSettings::read_id(&ws.folder(&path)?).is_some_and(|id| id == collection.id) {
                    folders.push(path.as_str().to_string());
                }
            }
            if folders.is_empty() {
                rows.push(BackupRow::without_folder(index, collection));
            }
            rows.extend(folders.iter().map(|folder| BackupRow::compared(ws, index, collection, folder)));
        }
        Ok(Self { ws: ws.clone(), contents: Arc::new(contents), rows })
    }

    pub fn rows(&self) -> &[BackupRow] {
        &self.rows
    }

    /// The same rows, compared with what is here now.
    pub fn looked_at_again(&self) -> Self {
        let again = |row: &BackupRow| {
            let collection = &self.contents.collections[row.collection];
            row.folder.as_ref().map_or_else(|| BackupRow::without_folder(row.collection, collection), |folder| BackupRow::compared(&self.ws, row.collection, collection, folder))
        };
        Self { ws: self.ws.clone(), contents: self.contents.clone(), rows: self.rows.iter().map(again).collect() }
    }

    /// `ticked`: places in `rows`. One that fails does not keep the others from being restored.
    pub fn restore(&self, ticked: &[usize]) -> RestoreResult {
        let mut result = RestoreResult::default();
        for row in ticked.iter().filter_map(|index| self.rows.get(*index)).filter(|row| row.may_tick()) {
            let Some(folder) = &row.folder else { continue };
            match restore_collection(&self.ws, &self.contents.collections[row.collection], row, folder) {
                Ok(Some((restored, kept))) => {
                    result.collections += 1;
                    result.restored.add(&restored);
                    result.kept += kept;
                }
                Ok(None) => result.changed.push(shown(folder)),
                Err(error) => result.failed.push((shown(folder), format!("{error:#}"))),
            }
        }
        result
    }
}

/// What was filled in and how much was kept. `None`: it is no longer as `row` showed it, and nothing was written.
fn restore_collection(ws: &Workspace, collection: &BackedUpCollection, row: &BackupRow, folder: &str) -> Result<Option<(Amounts, usize)>> {
    // Before anything is put aside.
    if BackupRow::compared(ws, row.collection, collection, folder) != *row {
        return Ok(None);
    }
    if row.sets_aside {
        // The vault last: while it is still there, a restore that was interrupted here starts over.
        set_unreadable_cookies_aside(ws.data_dir(), &row.id)?;
        set_unreadable_vault_aside(ws.data_dir(), &row.id)?;
    }
    let store = CollectionEnvironments::open(ws, folder)?;
    if store.trusted.id() != row.id {
        return Ok(None);
    }
    let _guard = store.lock()?;
    let values = values_in_files(ws, collection, folder)?;
    let (mut restored, mut is_as_shown) = (Amounts::default(), true);
    // One write for the whole collection: all of it or nothing. What the user has read is compared once more in here.
    store
        .trusted
        .update(|data| {
            is_as_shown = missing_hosts(collection, data) == row.new_hosts && plans(collection, data, &values) == row.environments;
            if !is_as_shown {
                return;
            }
            restored.hosts = row.new_hosts.len();
            data.allowed_hosts.extend(row.new_hosts.iter().cloned());
            for (environment, plan) in collection.environments.iter().zip(&row.environments) {
                restored.add(&plan.amounts());
                if !plan.changes_nothing() {
                    plan.carry_out(environment, data.environment_mut(&environment.name));
                }
            }
        })
        .context("nothing of it was stored")?;
    if !is_as_shown {
        return Ok(None);
    }
    for plan in &row.environments {
        plan.commands.iter().for_each(|(name, _)| store.trusted.drop_command_values(&plan.name, Some(name)));
    }
    bump_change_counter();
    Ok(Some((restored, row.environments.iter().map(|plan| plan.kept()).sum())))
}
