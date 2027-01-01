//! Environments: named sets of `{{variables}}`, one file per environment in
//! `<collection>/environments/<name>.env.json`. The file name is the environment's name.
//! Loading and saving live in `collection_environment_store`.

use crate::caller_policy::CallerPolicy;
use crate::item_path::ItemPath;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

pub(crate) const ENVIRONMENT_SUFFIX: &str = ".env.json";

/// Variable name to value, as used by substitution.
pub type VarMap = BTreeMap<String, String>;

fn yes() -> bool {
    true
}

/// Where a variable gets its value from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariableSource {
    #[default]
    Value,
    /// A command of the user (`command_secret_store`). The value is empty here, and in the file.
    Command,
}

impl VariableSource {
    fn is_value(&self) -> bool {
        *self == Self::Value
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvVar {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    /// Masked in the UI, hidden from the AI, and kept in the trusted store instead of the file.
    #[serde(default)]
    pub secret: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "VariableSource::is_value")]
    pub source: VariableSource,
}

impl EnvVar {
    /// A new variable: secret until the user says otherwise, and enabled.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self { key: key.into(), value: value.into(), secret: true, enabled: true, source: VariableSource::Value }
    }

    /// What a command prints is always a secret.
    pub(crate) fn take_from_command(&mut self) {
        (self.source, self.secret, self.value) = (VariableSource::Command, true, String::new());
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub variables: Vec<EnvVar>,
    /// Stricter caller defaults (see `CallerPolicy`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub production: bool,
    #[serde(default, skip_serializing_if = "is_default_policy")]
    pub policy: CallerPolicy,
}

fn is_default_policy(policy: &CallerPolicy) -> bool {
    *policy == CallerPolicy::default()
}

impl Environment {
    /// Enabled rows with a name; a later duplicate wins.
    pub fn vars(&self) -> VarMap {
        self.variables
            .iter()
            .filter(|var| var.enabled && !var.key.trim().is_empty())
            .map(|var| (var.key.trim().to_string(), var.value.clone()))
            .collect()
    }
}

/// A name is one `ItemPath` part: no separators, no `..`.
pub(crate) fn checked_name(name: &str) -> Result<String> {
    let path = ItemPath::parse(name).with_context(|| format!("invalid environment name: {name:?}"))?;
    ensure!(path.parent().is_none(), "an environment name can't contain /: {name}");
    Ok(path.as_str().to_string())
}

/// Environment names of one `environments` folder, in case-insensitive order.
pub(crate) fn environment_names(folder: &Path) -> Result<Vec<String>> {
    let context = "couldn't read the environment list";
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context(context),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.context(context)?;
        let file_name = entry.file_name().into_string().unwrap_or_default();
        if let Some(name) = file_name.strip_suffix(ENVIRONMENT_SUFFIX)
            && entry.file_type().context(context)?.is_file()
            && checked_name(name).is_ok_and(|checked| checked == name)
        {
            names.push(name.to_string());
        }
    }
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    Ok(names)
}
