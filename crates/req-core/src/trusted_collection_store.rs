//! What the app trusts about a collection and therefore keeps outside the workspace: allowed
//! hosts, per-environment `production` and caller policy, secret names and values, and how much
//! of each body the log keeps. The store is bound to the workspace and collection folder it was
//! created for: a `collection.json` copied or crafted elsewhere gets a new id and an empty store.
//! Setters are for the user (the UI); no tool calls them.

use crate::agent_approval_defaults::{ApprovalDefaults, Revoked};
use crate::caller_policy::CallerPolicy;
use crate::captured_values::{CapturedField, fields_of};
use crate::collection_settings::CollectionSettings;
use crate::command_secret::CommandSecret;
use crate::command_secret_cache::add_values;
use crate::cookie_jar_store::{CookieFile, CookieJarStore, read_cookies};
use crate::egress_guard::{is_exact_host, is_host_pattern};
use crate::hook_approvals::ApprovedHooks;
use crate::hook_write_approvals::{ConfirmedWrites, EndedEnvironments};
use crate::oauth2_settings::OAuthSettings;
use crate::secret_mask::SecretSet;
use crate::secret_vault::{VaultData, read_vault, update_vault};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Two first opens must not bind (or re-create) one collection twice.
static BIND: Mutex<()> = Mutex::new(());

/// Which request and response bodies the log keeps for a collection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    #[serde(rename = "none")]
    Off,
    /// Only when the outcome is not `ok`.
    Errors,
    #[default]
    All,
}

pub(crate) fn root_key(workspace: &Workspace) -> Result<String> {
    let root = std::fs::canonicalize(workspace.root()).context("cannot resolve the workspace folder")?;
    Ok(root.to_string_lossy().into_owned())
}

/// Holds secret values, so it deliberately has no `Debug`.
pub struct TrustedCollection {
    data_dir: PathBuf,
    id: String,
    data: VaultData,
    cookies: CookieFile,
}

impl TrustedCollection {
    pub fn open(workspace: &Workspace, collection: &str) -> Result<Self> {
        let name = workspace.collection_name(collection)?;
        let root = root_key(workspace)?;
        let data_dir = workspace.data_dir().to_path_buf();
        let _guard = BIND.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = CollectionSettings::load_or_create(workspace, collection)?;
        let mut found = read_vault(&data_dir, &settings.id)?;
        if found.as_ref().is_some_and(|data| !data.bound_to(&root, &name)) {
            // Another folder's id: never attach to it.
            settings.id = CollectionSettings::new_id()?;
            settings.save(workspace, collection)?;
            found = None;
        }
        let data = match found {
            Some(data) => data,
            None => {
                let data = VaultData { workspace_root: root, folder: name, ..Default::default() };
                // Another process may have made it a moment ago, and put something in.
                update_vault(&data_dir, &settings.id, |stored| {
                    if stored.workspace_root.is_empty() {
                        *stored = data.clone();
                    }
                })?;
                read_vault(&data_dir, &settings.id)?.unwrap_or(data)
            }
        };
        let cookies = read_cookies(&data_dir, &settings.id)?;
        Ok(Self { data_dir, id: settings.id, data, cookies })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Canonical folder of the project it is bound to.
    pub(crate) fn project(&self) -> &str {
        &self.data.workspace_root
    }

    pub(crate) fn commands(&self, environment: &str) -> BTreeMap<String, CommandSecret> {
        self.data.environment(environment).commands
    }

    /// Exact host or `*.suffix`, each with an optional `:port` and `http://`; see `egress_guard`.
    pub fn allowed_hosts(&self) -> &[String] {
        &self.data.allowed_hosts
    }

    pub fn capture_mode(&self) -> CaptureMode {
        self.data.capture
    }

    /// `(production, policy)`; an environment never configured is not production.
    pub fn environment_policy(&self, environment: &str) -> (bool, CallerPolicy) {
        let trusted = self.data.environment(environment);
        (trusted.production, trusted.policy)
    }

    pub fn set_allowed_hosts(&mut self, hosts: Vec<String>) -> Result<()> {
        let hosts: Vec<String> = hosts.iter().map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).collect();
        for host in &hosts {
            ensure!(is_host_pattern(host), "not a host pattern: {host}");
        }
        self.change(|data| {
            // One that is added again later starts without the mark.
            data.hosts_without_certificate_check.retain(|marked| hosts.contains(marked));
            data.allowed_hosts = hosts;
        })
    }

    /// Entries of the allowed hosts where agents may send secrets although the request does not check the certificate.
    pub fn hosts_without_certificate_check(&self) -> Vec<String> {
        self.data.hosts_without_certificate_check.iter().filter(|host| self.data.allowed_hosts.contains(host) && is_exact_host(host)).cloned().collect()
    }

    /// The user's click on the entry `host` in the collection settings, and nothing else.
    pub fn set_host_without_certificate_check(&mut self, host: &str, on: bool) -> Result<()> {
        ensure!(!on || is_exact_host(host), "this is only possible for one exact host, not for {host}");
        let known = self.current()?.allowed_hosts.iter().any(|known| known == host);
        ensure!(!on || known, "{host} is not an allowed host any more");
        self.change(|data| {
            data.hosts_without_certificate_check.retain(|marked| marked != host);
            if on {
                data.hosts_without_certificate_check.push(host.to_string());
            }
        })
    }

    /// Adds one entry (`egress_guard::pattern_for_url`) to those stored now. Called by `allow_shown_host`
    /// only, which knows what the user has read.
    pub(crate) fn allow_host(&mut self, host: &str) -> Result<()> {
        ensure!(is_host_pattern(host), "not a host pattern: {host}");
        self.change(|data| {
            if !data.allowed_hosts.iter().any(|known| known == host) {
                data.allowed_hosts.push(host.to_string());
            }
        })
    }

    pub fn set_capture_mode(&mut self, mode: CaptureMode) -> Result<()> {
        self.change(|data| data.capture = mode)
    }

    pub fn set_environment_policy(&mut self, environment: &str, production: bool, policy: CallerPolicy) -> Result<()> {
        self.change(|data| {
            let trusted = data.environment_mut(environment);
            (trusted.production, trusted.policy) = (production, policy);
        })
    }

    fn change(&mut self, edit: impl FnOnce(&mut VaultData)) -> Result<()> {
        self.update(edit)?;
        self.data = self.current()?;
        bump_change_counter();
        Ok(())
    }

    pub(crate) fn confirmed_captures(&self) -> &[String] {
        &self.data.confirmed_captures
    }

    /// What takes effect without a yes, by the setting "Agent approvals" as it is now.
    pub(crate) fn approval_defaults(&self) -> ApprovalDefaults {
        ApprovalDefaults::read(&self.data_dir, &self.data.revoked_defaults)
    }

    pub(crate) fn revoked_defaults(&self) -> &[Revoked] {
        &self.data.revoked_defaults
    }

    pub(crate) fn agent_scripts(&self) -> &[String] {
        &self.data.agent_scripts
    }

    pub(crate) fn approved_hooks(&self) -> &ApprovedHooks {
        &self.data.approved_hooks
    }

    pub(crate) fn ended_environments(&self) -> &EndedEnvironments {
        &self.data.ended_environments
    }

    pub(crate) fn confirmed_hook_writes(&self) -> &ConfirmedWrites {
        &self.data.confirmed_hook_writes
    }

    pub(crate) fn captured_fields(&self) -> Vec<CapturedField> {
        fields_of(&self.data)
    }

    pub(crate) fn oauth_of(&self, environment: &str) -> OAuthSettings {
        self.data.environment(environment).oauth
    }

    /// Works on what is stored now, so a sign-in that ends elsewhere meanwhile is not lost.
    pub(crate) fn change_oauth(&mut self, environment: &str, edit: impl FnOnce(&mut OAuthSettings)) -> Result<()> {
        self.change(|data| edit(&mut data.environment_mut(environment).oauth))
    }

    /// Names the lock of its environments; there is no file of that name.
    pub(crate) fn environments_lock(&self) -> PathBuf {
        self.data_dir.join("vault").join(format!("{}.environments", self.id))
    }

    pub(crate) fn cookie_jar(&self) -> CookieJarStore {
        CookieJarStore::of(&self.data_dir, &self.id)
    }

    /// The store as it is on disk now.
    pub(crate) fn current(&self) -> Result<VaultData> {
        Ok(read_vault(&self.data_dir, &self.id)?.unwrap_or_else(|| self.unfilled()))
    }

    pub(crate) fn update(&self, edit: impl FnOnce(&mut VaultData)) -> Result<()> {
        let empty = self.unfilled();
        update_vault(&self.data_dir, &self.id, |data| {
            // A file removed meanwhile is re-created with the same binding.
            if data.workspace_root.is_empty() {
                *data = empty;
            }
            edit(data);
        })
    }

    fn unfilled(&self) -> VaultData {
        VaultData { workspace_root: self.data.workspace_root.clone(), folder: self.data.folder.clone(), ..Default::default() }
    }

    pub(crate) fn secret(&self, environment: &str, name: &str) -> Option<String> {
        self.data.environment(environment).secrets.get(name).cloned()
    }

    /// Whether any environment has a secret variable `name`.
    pub(crate) fn has_secret(&self, name: &str) -> bool {
        self.data.environments.values().any(|env| env.secrets.contains_key(name.trim()))
    }

    /// Every secret, every value of a command and every cookie of every environment, so a value stored by a server is masked
    /// whichever environment reads it back.
    pub(crate) fn add_all_secrets(&self, set: &mut SecretSet) {
        self.data.add_secrets(set);
        add_values(&self.id, set);
        self.cookies.add_values(set);
    }
}
