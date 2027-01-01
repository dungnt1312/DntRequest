//! Environments of one collection: `<collection>/environments/<name>.env.json` holds names,
//! non-secret values and the `secret` / `enabled` flags. Secret values, `production` and the
//! policy live in the trusted store and win over the file. A loaded `Environment` has secrets
//! merged in, so it must never be handed to an agent or written to a log without masking.

use crate::app_paths::write_file_atomic;
use crate::caller_policy::CallerPolicy;
use crate::environment_store::{ENVIRONMENT_SUFFIX, EnvVar, Environment, VariableSource, checked_name, environment_names};
use crate::name_match::{same_entry, same_name};
use crate::trusted_collection_store::TrustedCollection;
use crate::vault_process_lock::{ProcessLock, lock_for};
use crate::workspace_store::{ENVIRONMENTS_DIR, Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Begins the error about a name that no environment has; the agent activity log knows it by this.
pub(crate) const ENVIRONMENT_NOT_FOUND: &str = "environment not found";

/// See `CollectionEnvironments::lock`.
static SAVE: Mutex<()> = Mutex::new(());

/// The workspace file: deliberately without anything that grants access.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct EnvironmentFile {
    name: String,
    variables: Vec<EnvVar>,
}

/// The rows of the environment file `file` as they are written there, without anything of the vault.
pub(crate) fn read_rows(file: &Path, name: &str) -> Result<Vec<EnvVar>> {
    let context = || format!("cannot read environment {name}");
    let text = std::fs::read_to_string(file).with_context(context)?;
    // Only the position is reported: the parser message could quote a value.
    let file: EnvironmentFile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| anyhow!("{}: invalid JSON at line {}, column {}", context(), e.line(), e.column()))?;
    Ok(file.variables)
}

pub struct CollectionEnvironments {
    pub(crate) workspace: Workspace,
    pub(crate) collection: String,
    folder: PathBuf,
    pub(crate) trusted: TrustedCollection,
}

impl CollectionEnvironments {
    pub fn open(workspace: &Workspace, collection: &str) -> Result<Self> {
        Self::of(workspace, collection, TrustedCollection::open(workspace, collection)?)
    }

    /// `trusted`: the store of `collection`, opened a moment ago. Loading an environment reads the vault anew all the same.
    pub(crate) fn of(workspace: &Workspace, collection: &str, trusted: TrustedCollection) -> Result<Self> {
        Ok(Self { workspace: workspace.clone(), collection: collection.to_string(), folder: workspace.collection_dir(collection)?.join(ENVIRONMENTS_DIR), trusted })
    }

    /// Held while an environment is read, changed and written, in its file and in the vault; also
    /// against another process. The vault's own lock is taken inside this one, never around it.
    pub(crate) fn lock(&self) -> Result<ProcessLock> {
        lock_for(&self.trusted.environments_lock(), &SAVE)
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.folder.join(format!("{name}{ENVIRONMENT_SUFFIX}"))
    }

    /// Names in case-insensitive order.
    pub fn list(&self) -> Result<Vec<String>> {
        environment_names(&self.folder)
    }

    /// The name as listed (see `name_match`), an exact match first.
    pub fn find(&self, name: &str) -> Result<Option<String>> {
        let (wanted, names) = (name.trim(), self.list()?);
        Ok(names.iter().find(|n| *n == wanted).or_else(|| names.iter().find(|n| same_name(n, wanted))).cloned())
    }

    /// The listed name, or `name` for a new environment. Refuses a spelling that Windows would
    /// open as another listed environment: its policy would not come with it.
    fn target_name(&self, name: &str) -> Result<String> {
        let name = checked_name(name)?;
        if let Some(found) = self.find(&name)? {
            return Ok(found);
        }
        ensure!(!self.file(&name).exists(), "an environment with another spelling of this name exists: {name}");
        Ok(name)
    }

    pub(crate) fn read(&self, name: &str) -> Result<Vec<EnvVar>> {
        read_rows(&self.file(name), name)
    }

    /// File rows overlaid with what the trusted store knows.
    pub(crate) fn merged(&self, name: &str, mut variables: Vec<EnvVar>) -> Result<Environment> {
        let trusted = self.trusted.current()?.environment(name);
        // A command of the vault wins over the file, and so does a value: a pulled file takes neither away.
        let in_file: BTreeSet<String> = variables.iter().filter(|v| v.source == VariableSource::Command).map(|v| v.key.trim().to_string()).collect();
        let from_command = |key: &str| trusted.commands.contains_key(key) || (in_file.contains(key) && trusted.secrets.get(key).is_none_or(String::is_empty));
        for var in &mut variables {
            var.source = VariableSource::Value;
            if let Some(value) = trusted.secrets.get(var.key.trim()) {
                (var.secret, var.value) = (true, value.clone());
            }
            if from_command(var.key.trim()) {
                var.take_from_command();
            }
        }
        // A row deleted from the file by hand does not make the store forget the secret.
        for (key, value) in &trusted.secrets {
            if !variables.iter().any(|v| v.key.trim() == key) {
                let mut var = EnvVar::new(key.clone(), value.clone());
                if from_command(key) {
                    var.take_from_command();
                }
                variables.push(var);
            }
        }
        Ok(Environment { name: name.to_string(), variables, production: trusted.production, policy: trusted.policy })
    }

    /// What the trusted store still knows of an environment whose file is gone.
    pub(crate) fn remembered(&self, name: &str) -> Result<Option<Environment>> {
        Ok(Some(self.merged(name.trim(), Vec::new())?).filter(|known| !known.variables.is_empty()))
    }

    pub fn load(&self, name: &str) -> Result<Environment> {
        let name = checked_name(name)?;
        let name = self.find(&name)?.with_context(|| format!("{ENVIRONMENT_NOT_FOUND}: {name}"))?;
        let variables = self.read(&name)?;
        self.merged(&name, variables)
    }

    /// Whether the migration may write `source`: the trusted store has no entry of that name, or
    /// one that grants and holds nothing beyond `source` (left by an interrupted run).
    pub(crate) fn may_receive(&self, source: &Environment) -> Result<bool> {
        let data = self.trusted.current()?;
        if !data.has_environment(&source.name) {
            return Ok(true);
        }
        let known = data.environment(&source.name);
        let own = |key: &str, value: &str| source.variables.iter().any(|v| v.secret && v.key.trim() == key && v.value == value);
        let settings = (known.production, known.policy);
        let untouched = settings == Default::default() || settings == (source.production, source.policy);
        Ok(untouched && known.secrets.iter().all(|(key, value)| own(key, value)))
    }

    /// The user's save: `env` is authoritative, including `production`, the policy and which
    /// variables are secret. Agents must use `set_variable`.
    pub fn save(&self, env: &Environment) -> Result<()> {
        let _guard = self.lock()?;
        self.write(env, Some((env.production, env.policy)))
    }

    pub(crate) fn write(&self, env: &Environment, grants: Option<(bool, CallerPolicy)>) -> Result<()> {
        let name = self.target_name(&env.name)?;
        let from_command: BTreeSet<&str> = env.variables.iter().filter(|v| v.source == VariableSource::Command).map(|v| v.key.trim()).collect();
        let secret_keys: BTreeSet<&str> = env.variables.iter().filter(|v| v.secret || from_command.contains(v.key.trim())).map(|v| v.key.trim()).collect();
        let mut variables = env.variables.clone();
        let mut secrets: BTreeMap<String, String> = BTreeMap::new();
        for var in variables.iter_mut().filter(|v| secret_keys.contains(v.key.trim())) {
            var.secret = true;
            if from_command.contains(var.key.trim()) {
                ensure!(var.value.is_empty() && !var.key.trim().is_empty(), "\"{}\" gets its value from a command: it needs a name and has no other value", var.key.trim());
                var.source = VariableSource::Command;
            }
            let value = std::mem::take(&mut var.value);
            let key = var.key.trim();
            if key.is_empty() {
                ensure!(value.is_empty(), "a secret value needs a variable name");
                continue;
            }
            let kept = secrets.entry(key.to_string()).or_default();
            if kept.is_empty() {
                *kept = value;
            } else if !value.is_empty() && *kept != value {
                bail!("secret variable \"{key}\" appears twice with different values");
            }
        }
        let text = serde_json::to_string_pretty(&EnvironmentFile { name: name.clone(), variables })?;
        // New values first, stale ones dropped only after the file is written: a failure in
        // between never loses a value.
        self.trusted.update(|data| data.environment_mut(&name).secrets.extend(secrets.clone()))?;
        std::fs::create_dir_all(&self.folder)
            .and_then(|()| write_file_atomic(&self.file(&name), text.as_bytes()))
            .with_context(|| format!("cannot save environment {name}"))?;
        let mut gone = Vec::new();
        self.trusted.update(|data| {
            let trusted = data.environment_mut(&name);
            trusted.secrets = secrets;
            gone = trusted.commands.keys().filter(|key| !from_command.contains(key.as_str())).cloned().collect();
            trusted.commands.retain(|key, _| from_command.contains(key.as_str()));
            trusted.command_values_to_hide.retain(|key, _| from_command.contains(key.as_str()));
            if let Some((production, policy)) = grants {
                (trusted.production, trusted.policy) = (production, policy);
            }
        })?;
        gone.iter().for_each(|key| self.trusted.drop_command_values(&name, Some(key)));
        bump_change_counter();
        Ok(())
    }

    /// Deleting an environment that does not exist is not an error.
    pub fn delete(&self, name: &str) -> Result<()> {
        let _guard = self.lock()?;
        let name = self.target_name(name)?;
        match std::fs::remove_file(self.file(&name)) {
            Ok(()) => bump_change_counter(),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("cannot delete environment {name}")),
        }
        self.trusted.update(|data| {
            data.end_environment(&name);
        })?;
        self.trusted.drop_command_values(&name, None);
        self.trusted.cookie_jar().clear(Some(&name), None).map(drop)
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let _guard = self.lock()?;
        let (from, to) = (checked_name(from)?, checked_name(to)?);
        let from = self.find(&from)?.with_context(|| format!("{ENVIRONMENT_NOT_FOUND}: {from}"))?;
        // Windows names ignore case, so `dev` -> `Dev` finds itself as the target.
        let same_key = same_name(&from, &to);
        ensure!(same_key || !self.file(&to).exists() || same_entry(&self.file(&from), &self.file(&to)), "environment already exists: {to}");
        if !same_key {
            let trusted = self.trusted.current()?.environment(&from);
            self.trusted.update(|data| *data.environment_mut(&to) = trusted)?;
        }
        std::fs::rename(self.file(&from), self.file(&to)).with_context(|| format!("cannot rename environment {from} to {to}"))?;
        if !same_key {
            self.trusted.update(|data| {
                data.end_environment(&from);
            })?;
            self.trusted.drop_command_values(&from, None);
            self.trusted.cookie_jar().rename(&from, &to)?;
        }
        bump_change_counter();
        Ok(())
    }
}
