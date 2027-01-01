//! What a secrets backup holds of each collection, and how it is read from the vaults of a workspace. Not in it, on
//! purpose: every approval and yes, hosts whose certificate is not checked, and values kept only to hide them.

use crate::caller_policy::CallerPolicy;
use crate::collection_settings::{CollectionSettings, SETTINGS_FILE, is_valid_id};
use crate::command_secret::CommandSecret;
use crate::egress_guard::is_host_pattern;
use crate::environment_store::{checked_name, environment_names};
use crate::item_path::ItemPath;
use crate::name_match::{fold, is_legacy_key};
use crate::oauth2_settings::OAuthSettings;
use crate::secret_backup::Amounts;
use crate::secret_vault::{TrustedEnvironment, read_vault};
use crate::trusted_collection_store::root_key;
use crate::workspace_store::{ENVIRONMENTS_DIR, Workspace};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroize;

/// These hold secret values, so they deliberately have no `Debug`.
#[derive(Serialize, Deserialize)]
pub(crate) struct BackupContents {
    pub collections: Vec<BackedUpCollection>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct BackedUpCollection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    #[serde(default)]
    pub environments: Vec<BackedUpEnvironment>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct BackedUpEnvironment {
    pub name: String,
    #[serde(default)]
    pub production: bool,
    #[serde(default)]
    pub policy: CallerPolicy,
    /// Only those with a value.
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    #[serde(default)]
    pub oauth: OAuthSettings,
    #[serde(default)]
    pub commands: BTreeMap<String, CommandSecret>,
}

impl Drop for BackedUpEnvironment {
    fn drop(&mut self) {
        self.secrets.values_mut().for_each(Zeroize::zeroize);
        self.oauth.client_secret.zeroize();
        self.oauth.refresh_token.zeroize();
        self.commands.values_mut().flat_map(|command| &mut command.arguments).for_each(Zeroize::zeroize);
    }
}

impl BackedUpEnvironment {
    fn of(name: String, trusted: &TrustedEnvironment) -> Self {
        // Which file a program is, and the hashes of scripts, are found out anew where it is restored.
        let command = |command: &CommandSecret| CommandSecret { resolved: String::new(), pinned: BTreeMap::new(), ..command.clone() };
        Self {
            name,
            production: trusted.production,
            policy: trusted.policy,
            secrets: trusted.secrets.iter().filter(|(_, value)| !value.is_empty()).map(|(key, value)| (key.clone(), value.clone())).collect(),
            oauth: trusted.oauth.clone(),
            commands: trusted.commands.iter().map(|(key, known)| (key.clone(), command(known))).collect(),
        }
    }

    fn is_empty(&self) -> bool {
        !self.production && self.policy == CallerPolicy::default() && self.secrets.is_empty() && self.oauth.is_default() && self.commands.is_empty()
    }
}

impl BackupContents {
    /// Everything the vaults of `ws` hold, and the collections whose vault belongs to another folder. One that cannot be
    /// read is an error that names its collection.
    pub fn of(ws: &Workspace) -> Result<(Self, Vec<String>)> {
        let (mut collections, mut skipped) = (Vec::new(), Vec::new());
        for path in ws.collection_paths()? {
            match read_collection(ws, &path).with_context(|| format!("The secrets of {path} cannot be read, so no backup was written"))? {
                Found::Secrets(collection) => collections.push(collection),
                Found::OfAnotherFolder => skipped.push(path.to_string()),
                Found::Nothing => {}
            }
        }
        Ok((Self { collections }, skipped))
    }

    /// Nothing the app itself would not have stored. Checked when written too: a file that cannot be restored is none.
    pub fn check(&self) -> Result<()> {
        for collection in &self.collections {
            ensure!(is_valid_id(&collection.id), "a collection in the backup has no valid id");
            ensure!(collection.allowed_hosts.iter().all(|host| is_host_pattern(host)), "an allowed host in the backup is not valid");
            for environment in &collection.environments {
                checked_name(&environment.name)?;
                ensure!(environment.secrets.keys().chain(environment.commands.keys()).all(|key| !key.trim().is_empty()), "a secret in the backup has no name");
                environment.commands.values().try_for_each(CommandSecret::check)?;
            }
        }
        Ok(())
    }
}

impl BackedUpCollection {
    pub fn amounts(&self) -> Amounts {
        let mut amounts = Amounts { hosts: self.allowed_hosts.len(), ..Default::default() };
        for environment in &self.environments {
            amounts.secrets += environment.secrets.len();
            amounts.sign_ins += usize::from(!environment.oauth.is_default());
            amounts.commands += environment.commands.len();
            amounts.settings += usize::from(environment.production || environment.policy != CallerPolicy::default());
        }
        amounts
    }
}

enum Found {
    Secrets(BackedUpCollection),
    /// A vault of another folder is not that of this collection.
    OfAnotherFolder,
    Nothing,
}

fn read_collection(ws: &Workspace, path: &ItemPath) -> Result<Found> {
    let (name, folder) = (path.as_str(), ws.folder(path)?);
    if !folder.join(SETTINGS_FILE).try_exists()? {
        return Ok(Found::Nothing);
    }
    let id = CollectionSettings::load_or_create(ws, name)?.id;
    let Some(data) = read_vault(ws.data_dir(), &id)? else { return Ok(Found::Nothing) };
    if !data.bound_to(&root_key(ws)?, name) {
        return Ok(Found::OfAnotherFolder);
    }
    let listed = environment_names(&folder.join(ENVIRONMENTS_DIR))?;
    // As on disk; the vault has the lower-case name only.
    let shown = |key: &String| listed.iter().find(|name| fold(name) == *key || is_legacy_key(key, name)).unwrap_or(key).clone();
    let environments: Vec<_> = data.environments.iter().map(|(key, trusted)| BackedUpEnvironment::of(shown(key), trusted)).filter(|environment| !environment.is_empty()).collect();
    if environments.is_empty() && data.allowed_hosts.is_empty() {
        return Ok(Found::Nothing);
    }
    Ok(Found::Secrets(BackedUpCollection { id, name: name.to_string(), allowed_hosts: data.allowed_hosts.clone(), environments }))
}
