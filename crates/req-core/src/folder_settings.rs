//! What requests inherit from their folders: base URL, auth, headers and plain variables, beside its description. A folder
//! keeps them in `folder.json`, the collection itself in the same fields of `collection.json`.
//! Variables here are never secret (a secret belongs to an environment) and never stand in for one: a
//! secret of the environment wins, whichever was there first. Nothing here grants anything: the merged request passes the same egress guard as a hand-written one.

use crate::app_paths::write_file_atomic;
use crate::collection_settings::CollectionSettings;
use crate::environment_store::{EnvVar, Environment};
use crate::item_path::ItemPath;
use crate::request_hooks::Hooks;
use crate::request_model::{AuthConfig, KeyValue, RequestDoc};
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_substitution::is_reserved_name;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::PathBuf;

pub(crate) const FOLDER_FILE: &str = "folder.json";

fn is_inherit(auth: &AuthConfig) -> bool {
    *auth == AuthConfig::Inherit
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderSettings {
    /// Put before a request URL that starts with `/` (or is empty).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
    #[serde(skip_serializing_if = "is_inherit")]
    pub auth: AuthConfig,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    /// Win over the visible variables of the environment.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<KeyValue>,
    /// Scripts around every send below; they run only after the user's yes (`hook_approvals`).
    #[serde(skip_serializing_if = "Hooks::is_nothing")]
    pub hooks: Hooks,
    /// Markdown notes about the folder, for people and agents; nothing is sent or inherited of it.
    #[serde(alias = "description", skip_serializing_if = "String::is_empty")]
    pub docs: String,
}

impl Default for FolderSettings {
    fn default() -> Self {
        Self { base_url: String::new(), auth: AuthConfig::Inherit, headers: Vec::new(), variables: Vec::new(), hooks: Hooks::default(), docs: String::new() }
    }
}

impl Workspace {
    pub(crate) fn folder_settings_file(&self, folder: &ItemPath) -> Result<PathBuf> {
        let dir = self.folder(folder)?;
        ensure!(dir.is_dir(), "folder not found: {folder}");
        Ok(dir.join(if folder.parent().is_none() { crate::collection_settings::SETTINGS_FILE } else { FOLDER_FILE }))
    }

    /// The folder's own settings; defaults when it has none.
    pub fn read_folder_settings(&self, folder: &ItemPath) -> Result<FolderSettings> {
        let file = self.folder_settings_file(folder)?;
        match std::fs::read_to_string(&file) {
            // Windows editors may save a byte order mark, which serde_json refuses.
            Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).with_context(|| format!("couldn't read the settings of folder {folder}")),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(FolderSettings::default()),
            Err(error) => Err(error).with_context(|| format!("couldn't read the settings of folder {folder}")),
        }
    }

    pub fn write_folder_settings(&self, folder: &ItemPath, settings: &FolderSettings) -> Result<()> {
        let file = self.folder_settings_file(folder)?;
        if folder.parent().is_none() {
            return CollectionSettings::update(self, folder.as_str(), |collection| collection.shared = settings.clone());
        }
        let text = serde_json::to_string_pretty(settings)?;
        write_file_atomic(&file, text.as_bytes()).with_context(|| format!("couldn't save the settings of folder {folder}"))?;
        bump_change_counter();
        Ok(())
    }
}

/// A value and the folder it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct FromFolder<T> {
    pub value: T,
    pub folder: String,
}

/// Everything a request in one folder inherits, the nearest folder winning.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inherited {
    pub base_url: Option<FromFolder<String>>,
    pub auth: Option<FromFolder<AuthConfig>>,
    pub headers: Vec<FromFolder<KeyValue>>,
    pub variables: Vec<FromFolder<KeyValue>>,
    /// Of the folders that have any, the nearest first.
    pub hooks: Vec<FromFolder<Hooks>>,
}

fn named(row: &KeyValue) -> bool {
    row.enabled && !row.key.trim().is_empty()
}

fn same_header(a: &KeyValue, b: &KeyValue) -> bool {
    a.key.trim().eq_ignore_ascii_case(b.key.trim())
}

impl Inherited {
    /// Settings of `folder` and its parents; `None` (a draft, a request in the root) inherits nothing.
    pub fn load(ws: &Workspace, folder: Option<&ItemPath>) -> Result<Self> {
        Self::load_from(folder, |folder| ws.read_folder_settings(folder))
    }

    /// The same with the settings of each folder from `read`: as they were, or as they would be.
    pub(crate) fn load_from(folder: Option<&ItemPath>, read: impl Fn(&ItemPath) -> Result<FolderSettings>) -> Result<Self> {
        let mut out = Self::default();
        let mut next = folder.cloned();
        while let Some(folder) = next {
            let settings = read(&folder)?;
            let from = folder.as_str().to_string();
            if out.base_url.is_none() && !settings.base_url.trim().is_empty() {
                out.base_url = Some(FromFolder { value: settings.base_url.trim().to_string(), folder: from.clone() });
            }
            if out.auth.is_none() && settings.auth != AuthConfig::Inherit {
                out.auth = Some(FromFolder { value: settings.auth, folder: from.clone() });
            }
            // Rows of one folder may repeat a header; only a nearer folder replaces it.
            let headers: Vec<_> = settings.headers.into_iter().filter(|h| named(h) && !out.headers.iter().any(|known| same_header(&known.value, h))).collect();
            out.headers.extend(headers.into_iter().map(|value| FromFolder { value, folder: from.clone() }));
            // The last duplicate of a folder wins, as in an environment.
            for value in settings.variables.into_iter().rev().filter(named) {
                if !out.variables.iter().any(|known| known.value.key.trim() == value.key.trim()) {
                    out.variables.push(FromFolder { value, folder: from.clone() });
                }
            }
            if !settings.hooks.is_empty() {
                out.hooks.push(FromFolder { value: settings.hooks.without_imported(), folder: from });
            }
            next = folder.parent();
        }
        Ok(out)
    }

    /// For the request at `path`.
    pub fn of_request(ws: &Workspace, path: &ItemPath) -> Result<Self> {
        Self::load(ws, path.parent().as_ref())
    }

    /// `doc` with everything it inherits written out. Its own values win: an enabled header of the
    /// same name, an auth other than "inherit", a URL that names its host.
    pub fn apply(&self, doc: &RequestDoc) -> RequestDoc {
        let mut doc = doc.clone();
        if doc.auth == AuthConfig::Inherit {
            doc.auth = self.auth.as_ref().map_or(AuthConfig::None, |auth| auth.value.clone());
        }
        doc.auth = doc.auth.as_sent();
        let own = doc.headers.len();
        for header in &self.headers {
            if !doc.headers[..own].iter().any(|h| h.enabled && same_header(h, &header.value)) {
                doc.headers.push(header.value.clone());
            }
        }
        let url = doc.url.trim();
        if let Some(base) = self.base_url.as_ref().filter(|_| url.is_empty() || url.starts_with('/')) {
            doc.url = if url.is_empty() { base.value.clone() } else { format!("{}{url}", base.value.trim_end_matches('/')) };
        }
        doc
    }

    /// The variables a request sees: the environment's, with folder variables on top (not secret).
    /// Folder variables named like a secret of the environment, or like something the app fills in
    /// itself, are left out: they would quietly send another account's token.
    pub fn scope(&self, environment: Option<&Environment>) -> Environment {
        let mut scope = environment.cloned().unwrap_or_default();
        let is_secret = |name: &str| scope.variables.iter().any(|var| var.secret && var.key.trim() == name);
        let own: Vec<&FromFolder<KeyValue>> = self.variables.iter().filter(|v| !is_reserved_name(&v.value.key) && !is_secret(v.value.key.trim())).collect();
        scope.variables.retain(|var| !own.iter().any(|v| v.value.key.trim() == var.key.trim()));
        scope.variables.extend(own.iter().map(|v| EnvVar { secret: false, ..EnvVar::new(v.value.key.trim(), v.value.value.clone()) }));
        scope
    }
}

/// Folder variables of the collection without effect, as (folder, name): a secret of an environment has
/// the same name, or the app fills the name in itself. For a warning to the user.
pub fn ignored_variables(ws: &Workspace, collection: &str) -> Result<Vec<(String, String)>> {
    let trusted = TrustedCollection::open(ws, collection)?;
    let mut found = Vec::new();
    for folder in ws.folder_paths(&ItemPath::parse(collection)?)? {
        let variables = ws.read_folder_settings(&folder)?.variables;
        found.extend(variables.iter().filter(|v| named(v) && (is_reserved_name(&v.key) || trusted.has_secret(&v.key))).map(|v| (folder.as_str().to_string(), v.key.trim().to_string())));
    }
    Ok(found)
}
