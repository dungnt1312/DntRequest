//! The trusted store file of one collection: a DPAPI-encrypted
//! `<data dir>/vault/<collection id>.vault` holding everything a workspace file must not be able
//! to decide (secret values, hosts, policies) plus the folder it belongs to. Only
//! `trusted_collection_*` and the environment store read it, after checking that binding. DPAPI
//! protects against other users and copied files, not against a program running as the same user.

use crate::agent_approval_defaults::Revoked;
use crate::app_paths::{now_ms, write_file_atomic};
use crate::caller_policy::CallerPolicy;
use crate::captured_values::CapturedField;
use crate::collection_settings::is_valid_id;
use crate::command_secret::CommandSecret;
use crate::command_secret_seen_values::{SeenValues, add_seen_values};
use crate::hook_approvals::ApprovedHooks;
use crate::hook_made_values::HookMadeValues;
use crate::hook_write_approvals::{ConfirmedWrites, EndedEnvironments};
use crate::name_match::{fold, is_legacy_key, same_name};
use crate::oauth2_settings::OAuthSettings;
use crate::schedule_approvals::ApprovedJob;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::CaptureMode;
use crate::value_panel_approvals::ConfirmedPanels;
use crate::vault_process_lock::lock_for;
use crate::windows_dpapi_secret::{protect, unprotect};
use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Read-modify-write is for one at a time, also across processes (`vault_process_lock`).
static WRITE: Mutex<()> = Mutex::new(());

/// Holds secret values, so it deliberately has no `Debug`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct VaultData {
    /// Canonical workspace folder and collection folder name this vault was created for.
    pub workspace_root: String,
    pub folder: String,
    pub allowed_hosts: Vec<String>,
    /// Those of them agents may send a secret to although the request does not check the certificate. Only the user's
    /// click in the collection settings puts one in (`TrustedCollection::set_host_without_certificate_check`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts_without_certificate_check: Vec<String>,
    pub capture: CaptureMode,
    /// Keyed by `name_match::fold` of the environment name.
    pub environments: BTreeMap<String, TrustedEnvironment>,
    /// How often an environment of that name was deleted or got another name: a yes to a write is for one of them
    /// (`hook_write_approvals`). Keyed like `environments`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub ended_environments: EndedEnvironments,
    /// Panels and checks the user lets run by themselves (`schedule_approvals`).
    pub schedules: BTreeMap<String, ApprovedJob>,
    /// Response fields that were captured once (`captured_values`).
    pub captured_fields: Vec<CapturedField>,
    /// Captures the user said yes to, as `capture_yes_key::capture_key`. The field
    /// `confirmed_captures` of earlier builds is not read: they put every capture they found into it.
    #[serde(rename = "captures_confirmed_by_user")]
    pub confirmed_captures: Vec<String>,
    /// Value panels the user said yes to (`value_panel_approvals`).
    #[serde(rename = "value_panels_confirmed_with_address")]
    pub confirmed_value_panels: ConfirmedPanels,
    /// What earlier builds had for that, panel name -> hash: a yes that did not cover where the request goes. It
    /// counts for the reason why a panel waits, and for nothing else. Untyped, so that no old form of it damages the vault.
    #[serde(rename = "value_panels_confirmed_by_user", skip_serializing_if = "serde_json::Value::is_null")]
    pub value_panels_of_older_version: serde_json::Value,
    /// Hook scripts the user said yes to. Only `hook_approvals` changes them.
    #[serde(skip_serializing_if = "ApprovedHooks::is_empty")]
    pub approved_hooks: ApprovedHooks,
    /// Variables those may write. Only `hook_write_approvals` and a yes to a script change them.
    #[serde(skip_serializing_if = "ConfirmedWrites::is_empty")]
    pub confirmed_hook_writes: ConfirmedWrites,
    /// Where the user revoked what the setting "Agent approvals" had let through. Only `agent_approval_defaults` adds one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub revoked_defaults: Vec<Revoked>,
    /// See `agent_written_scripts`: who wrote them, not that they may run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agent_scripts: Vec<String>,
    /// What hooks made, to hide it and for nothing else.
    #[serde(skip_serializing_if = "HookMadeValues::is_empty")]
    pub hook_made_values: HookMadeValues,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TrustedEnvironment {
    pub production: bool,
    pub policy: CallerPolicy,
    /// Every secret variable name, with its value (empty when none was set).
    pub secrets: BTreeMap<String, String>,
    /// Endpoints, client and refresh token.
    #[serde(skip_serializing_if = "OAuthSettings::is_default")]
    pub oauth: OAuthSettings,
    /// By the name of the variable. Only `command_secret_store` puts one in.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub commands: BTreeMap<String, CommandSecret>,
    /// The values those had, to hide them and for nothing else.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub command_values_to_hide: SeenValues,
}

impl TrustedEnvironment {
    /// Its secrets, with the values its commands had.
    pub fn add_secrets(&self, set: &mut SecretSet) {
        for (name, value) in &self.secrets {
            set.add(name, value);
        }
        self.oauth.add_secrets(set);
        add_seen_values(&self.command_values_to_hide, set);
    }
}

impl VaultData {
    pub fn bound_to(&self, workspace_root: &str, folder: &str) -> bool {
        let root = &self.workspace_root;
        let same_root = root == workspace_root || (cfg!(windows) && (same_name(root, workspace_root) || is_legacy_key(root, workspace_root)));
        same_root && same_name(&self.folder, folder)
    }

    /// The key an entry of `name` is stored under, also when an older version wrote it.
    fn stored_key(&self, name: &str) -> Option<String> {
        let key = fold(name);
        if self.environments.contains_key(&key) {
            return Some(key);
        }
        self.environments.keys().find(|stored| is_legacy_key(stored, name)).cloned()
    }

    /// The secrets of every environment, with the values their commands had, and what hooks made.
    pub fn add_secrets(&self, set: &mut SecretSet) {
        self.environments.values().for_each(|trusted| trusted.add_secrets(set));
        self.hook_made_values.add_to(set);
    }

    pub fn has_environment(&self, name: &str) -> bool {
        self.stored_key(name).is_some()
    }

    pub fn environment(&self, name: &str) -> TrustedEnvironment {
        self.stored_key(name).and_then(|key| self.environments.get(&key)).cloned().unwrap_or_default()
    }

    pub fn environment_mut(&mut self, name: &str) -> &mut TrustedEnvironment {
        let known = self.remove_environment(name).unwrap_or_default();
        self.environments.entry(fold(name)).or_insert(known)
    }

    /// The user deleted or renamed it: another one of this name starts from nothing.
    pub fn end_environment(&mut self, name: &str) {
        self.remove_environment(name);
        *self.ended_environments.entry(fold(name)).or_default() += 1;
    }

    pub fn remove_environment(&mut self, name: &str) -> Option<TrustedEnvironment> {
        self.stored_key(name).and_then(|key| self.environments.remove(&key))
    }
}

/// Every vault of this computer.
pub(crate) fn vault_ids(data_dir: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(data_dir.join("vault")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("cannot list the secret vaults"),
    };
    let vaults = entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|e| e == "vault"));
    Ok(vaults.filter_map(|path| Some(path.file_stem()?.to_str()?.to_string())).filter(|id| is_valid_id(id)).collect())
}

fn vault_file(data_dir: &Path, id: &str) -> Result<PathBuf> {
    ensure!(is_valid_id(id), "invalid collection id");
    Ok(data_dir.join("vault").join(format!("{id}.vault")))
}

/// `None` when there is no file; an unreadable one is an error, never silently replaced.
pub(crate) fn read_vault(data_dir: &Path, id: &str) -> Result<Option<VaultData>> {
    let blob = match std::fs::read(vault_file(data_dir, id)?) {
        Ok(blob) => blob,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("cannot read the secret vault"),
    };
    decoded(&blob).map(Some)
}

fn decoded(blob: &[u8]) -> Result<VaultData> {
    let plain = unprotect(blob).context("cannot decrypt the secret vault")?;
    // The parser message could quote a value, so it is dropped.
    serde_json::from_slice(&plain).map_err(|_| anyhow!("the secret vault is damaged"))
}

/// Whether there is a vault of another Windows user or computer, or a damaged one. A file that cannot be opened is an
/// error instead: it may be readable in a moment.
pub(crate) fn is_vault_unreadable(data_dir: &Path, id: &str) -> Result<bool> {
    match std::fs::read(vault_file(data_dir, id)?) {
        Ok(blob) => Ok(decoded(&blob).is_err()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("cannot read the secret vault"),
    }
}

/// Makes room for a backup the user restores. Renamed, never deleted: its own computer can still read it.
pub(crate) fn set_unreadable_vault_aside(data_dir: &Path, id: &str) -> Result<()> {
    let file = vault_file(data_dir, id)?;
    let _guard = lock_for(&file, &WRITE)?;
    if is_vault_unreadable(data_dir, id)? {
        std::fs::rename(&file, file.with_extension(format!("vault-unreadable-{}", now_ms()))).context("cannot put the unreadable vault aside")?;
    }
    Ok(())
}

/// Re-reads under the lock so other writes are kept, then writes atomically.
pub(crate) fn update_vault(data_dir: &Path, id: &str, edit: impl FnOnce(&mut VaultData)) -> Result<()> {
    let file = vault_file(data_dir, id)?;
    let _guard = lock_for(&file, &WRITE)?;
    let before = read_vault(data_dir, id)?;
    let mut data = before.clone().unwrap_or_default();
    edit(&mut data);
    if before.as_ref() == Some(&data) {
        return Ok(());
    }
    let blob = protect(&serde_json::to_vec(&data)?).context("cannot encrypt the secret vault")?;
    write_file_atomic(&file, &blob).context("cannot write the secret vault")
}

pub(crate) fn remove_vault(data_dir: &Path, id: &str) -> Result<()> {
    let file = vault_file(data_dir, id)?;
    let _guard = lock_for(&file, &WRITE)?;
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error).context("cannot delete the secret vault"),
        _ => Ok(()),
    }
}
