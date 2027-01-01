//! One collection of a backup compared with the folder that has its id: what the preview shows, and what a restore has to
//! find unchanged before it writes anything.

use crate::collection_environment_store::{CollectionEnvironments, read_rows};
use crate::collection_settings::CollectionSettings;
use crate::cookie_jar_store::are_cookies_unreadable;
use crate::environment_store::{ENVIRONMENT_SUFFIX, environment_names};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::secret_backup::Amounts;
use crate::secret_backup_contents::BackedUpCollection;
use crate::secret_backup_plan::{EnvironmentPlan, names, plan, shown};
use crate::secret_vault::{VaultData, is_vault_unreadable, read_vault};
use crate::trusted_collection_store::root_key;
use crate::workspace_store::{ENVIRONMENTS_DIR, Workspace};
use anyhow::{Context, Result};
use std::collections::BTreeSet;

/// A collection of the backup and the folder that has its id, if one does.
#[derive(PartialEq)]
pub struct BackupRow {
    /// As it was called when the backup was written.
    pub name: String,
    pub folder: Option<String>,
    /// Its place in the backup.
    pub(crate) collection: usize,
    /// The id of the folder now. A folder that had copied the id of another one has got a new one by then.
    pub(crate) id: String,
    copied_id: bool,
    pub(crate) sets_aside: bool,
    problem: Option<String>,
    amounts: Amounts,
    pub(crate) new_hosts: Vec<String>,
    pub(crate) environments: Vec<EnvironmentPlan>,
}

impl BackupRow {
    pub(crate) fn without_folder(index: usize, collection: &BackedUpCollection) -> Self {
        Self {
            name: shown(&collection.name),
            folder: None,
            collection: index,
            id: collection.id.clone(),
            copied_id: false,
            sets_aside: false,
            problem: None,
            amounts: collection.amounts(),
            new_hosts: Vec::new(),
            environments: Vec::new(),
        }
    }

    pub(crate) fn compared(ws: &Workspace, index: usize, collection: &BackedUpCollection, folder: &str) -> Self {
        let mut row = Self { folder: Some(folder.to_string()), ..Self::without_folder(index, collection) };
        if let Err(error) = row.compare(ws, collection, folder) {
            row.problem = Some(format!("Its secrets cannot be restored: {error:#}"));
        }
        row
    }

    fn compare(&mut self, ws: &Workspace, collection: &BackedUpCollection, folder: &str) -> Result<()> {
        self.id = CollectionSettings::read_id(&ws.folder(&ItemPath::parse(folder)?)?).context("its collection.json has no valid id")?;
        let data_dir = ws.data_dir();
        let vault_unreadable = is_vault_unreadable(data_dir, &self.id)?;
        let vault = if vault_unreadable { None } else { read_vault(data_dir, &self.id)? };
        let root = root_key(ws)?;
        let is_of_another = vault.as_ref().is_some_and(|data| !data.bound_to(&root, folder));
        // Each by itself: an earlier restore may have been interrupted between the two.
        self.sets_aside = !is_of_another && (vault_unreadable || are_cookies_unreadable(data_dir, &self.id)?);
        let here = if self.sets_aside {
            vault.unwrap_or_default()
        } else {
            // Gives a folder that copied the id of another one an id and a vault of its own, as opening it always does.
            let store = CollectionEnvironments::open(ws, folder)?;
            self.id = store.trusted.id().to_string();
            store.trusted.current()?
        };
        self.copied_id = self.id != collection.id;
        self.new_hosts = missing_hosts(collection, &here);
        self.environments = plans(collection, &here, &values_in_files(ws, collection, folder)?);
        Ok(())
    }

    pub fn may_tick(&self) -> bool {
        self.folder.is_some() && self.problem.is_none()
    }

    /// Never with a warning: that may be somebody else's collection.
    pub fn ticked_at_first(&self) -> bool {
        self.may_tick() && self.warning().is_none()
    }

    /// Why the folder may not be the collection the backup was made of.
    pub fn warning(&self) -> Option<&'static str> {
        let folder = self.folder.as_deref()?;
        if self.copied_id {
            return Some("The id of this collection belongs to another folder on this computer, so this one is a copy. Tick it only if the copy is yours and should have the secrets too.");
        }
        (!same_name(folder, &self.name)).then_some("The folder has another name than in the backup. Tick it only if it is the same collection.")
    }

    /// What a tick does, or why there can be none.
    pub fn lines(&self) -> Vec<String> {
        if self.folder.is_none() {
            return vec![format!("{}. This collection is not in the open project: open the project that has it, or copy its folder here, then choose the file again", self.amounts.text())];
        }
        if let Some(problem) = &self.problem {
            return vec![problem.clone()];
        }
        let mut lines = Vec::new();
        if self.sets_aside {
            lines.push("Secrets or cookies stored here cannot be read by this Windows user. They are put aside, not deleted, before the backup is restored".to_string());
        }
        if !self.new_hosts.is_empty() {
            lines.push(format!("Secrets may go to: {}", names(&self.new_hosts)));
        }
        lines.extend(self.environments.iter().flat_map(EnvironmentPlan::lines));
        if lines.is_empty() {
            lines.push("Everything in the backup is here already".into());
        }
        lines
    }
}

pub(crate) fn missing_hosts(collection: &BackedUpCollection, here: &VaultData) -> Vec<String> {
    collection.allowed_hosts.iter().filter(|host| !here.allowed_hosts.contains(host)).cloned().collect()
}

/// `values`: see `values_in_files`.
pub(crate) fn plans(collection: &BackedUpCollection, here: &VaultData, values: &[BTreeSet<String>]) -> Vec<EnvironmentPlan> {
    let known = |name: &str| here.has_environment(name).then(|| here.environment(name));
    collection.environments.iter().zip(values).map(|(environment, has_value)| plan(environment, known(&environment.name).as_ref(), has_value)).collect()
}

/// For each environment of the backup the variables that have a value in the environment file itself.
pub(crate) fn values_in_files(ws: &Workspace, collection: &BackedUpCollection, folder: &str) -> Result<Vec<BTreeSet<String>>> {
    let dir = ws.collection_dir(folder)?.join(ENVIRONMENTS_DIR);
    let listed = environment_names(&dir)?;
    let in_file = |environment: &str| -> Result<BTreeSet<String>> {
        let Some(name) = listed.iter().find(|name| same_name(name, environment)) else { return Ok(BTreeSet::new()) };
        let rows = read_rows(&dir.join(format!("{name}{ENVIRONMENT_SUFFIX}")), name)?;
        Ok(rows.into_iter().filter(|row| !row.value.is_empty()).map(|row| row.key.trim().to_string()).collect())
    };
    collection.environments.iter().map(|environment| in_file(&environment.name)).collect()
}
