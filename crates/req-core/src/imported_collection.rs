//! A parsed foreign collection (Insomnia, HAR, Bruno, `.http`) and the one place that writes it: as
//! a new collection, names made safe, literal credentials moved to the vault first.

use crate::collection_environment_store::CollectionEnvironments;
use crate::default_environment_choice::ensure_default_environment;
use crate::environment_store::{EnvVar, Environment};
use crate::folder_settings::FolderSettings;
use crate::import_size_limits::{count_items, ensure_item_count};
use crate::item_path::ItemPath;
use crate::postman_collection_import::{ImportSummary, free_name, safe_name};
use crate::postman_variables_import::{ImportedSecrets, unusable_names};
use crate::request_model::RequestDoc;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};

pub(crate) enum ImportedItem {
    Folder { name: String, settings: FolderSettings, items: Vec<ImportedItem> },
    Request { name: String, doc: Box<RequestDoc> },
}

#[derive(Default)]
pub(crate) struct ImportedCollection {
    pub name: String,
    pub settings: FolderSettings,
    pub items: Vec<ImportedItem>,
    /// Each becomes an environment of the collection; the first one its default.
    pub environments: Vec<(String, Vec<EnvVar>)>,
    /// What was left out, for the user.
    pub skipped: Vec<String>,
}

/// A name for a new collection that nothing uses yet.
pub(crate) fn new_collection_name(ws: &Workspace, name: &str) -> Result<String> {
    // `environments/` and `.trash/` belong to the stores.
    free_name(&safe_name(name, "collection"), |n| Ok(n.eq_ignore_ascii_case("environments") || n.eq_ignore_ascii_case(".trash") || ws.exists(&ItemPath::parse(n)?)))
}

struct Writer<'a> {
    ws: &'a Workspace,
    secrets: ImportedSecrets,
    requests: usize,
}

impl Writer<'_> {
    fn settings(&mut self, mut settings: FolderSettings, path: &ItemPath) -> Result<()> {
        settings.auth = self.secrets.without_literals(settings.auth);
        self.secrets.seal_rows(&mut settings.headers);
        self.secrets.seal_rows(&mut settings.variables);
        if settings != FolderSettings::default() {
            self.ws.write_folder_settings(path, &settings)?;
        }
        Ok(())
    }

    fn items(&mut self, items: Vec<ImportedItem>, folder: &ItemPath) -> Result<()> {
        for item in items {
            let (name, fallback) = match &item {
                ImportedItem::Folder { name, .. } => (name, "folder"),
                ImportedItem::Request { name, .. } => (name, "request"),
            };
            let name = free_name(&safe_name(name, fallback), |n| Ok(self.ws.exists(&folder.join(n)?)))?;
            let path = folder.join(&name)?;
            match item {
                ImportedItem::Folder { settings, items, .. } => {
                    self.ws.create_folder(&path)?;
                    self.settings(settings, &path)?;
                    self.items(items, &path)?;
                }
                ImportedItem::Request { mut doc, .. } => {
                    self.secrets.seal_request(&mut doc);
                    self.ws.write_request(&path, &doc).with_context(|| format!("couldn't write request {path}"))?;
                    self.requests += 1;
                }
            }
        }
        Ok(())
    }
}

fn write(ws: &Workspace, root: &ItemPath, imported: ImportedCollection) -> Result<usize> {
    let known = imported.environments.iter().flat_map(|(_, variables)| variables.iter().map(|v| v.key.clone())).collect();
    let mut writer = Writer { ws, secrets: ImportedSecrets(Vec::new(), known), requests: 0 };
    writer.settings(imported.settings, root)?;
    writer.items(imported.items, root)?;
    let mut environments = imported.environments;
    if environments.is_empty() && !writer.secrets.0.is_empty() {
        environments.push((root.as_str().to_string(), Vec::new()));
    }
    let store = CollectionEnvironments::open(ws, root.as_str())?;
    let mut first = None;
    for (name, mut variables) in environments {
        // Requests refer to the moved credentials whichever environment is selected.
        variables.extend(writer.secrets.0.iter().filter(|s| !variables.iter().any(|v| v.key == s.key)).cloned().collect::<Vec<_>>());
        let name = free_name(&safe_name(&name, "imported"), |n| Ok(store.find(n)?.is_some()))?;
        store.save(&Environment { name: name.clone(), variables, ..Default::default() })?;
        first.get_or_insert(name);
    }
    ensure_default_environment(ws, root.as_str(), first.as_deref())?;
    Ok(writer.requests)
}

/// Nothing that exists is overwritten; a failed import leaves nothing behind.
pub(crate) fn write_collection(ws: &Workspace, mut imported: ImportedCollection) -> Result<ImportSummary> {
    ensure_item_count(count_items(&imported.items))?;
    let collection = new_collection_name(ws, &imported.name)?;
    let root = ItemPath::parse(&collection)?;
    let mut skipped = std::mem::take(&mut imported.skipped);
    skipped.extend(unusable_names(imported.environments.iter().flat_map(|(_, variables)| variables).map(|v| v.key.as_str())));
    ws.create_folder(&root)?;
    match write(ws, &root, imported) {
        Ok(requests) => Ok(ImportSummary { collection, requests, skipped }),
        Err(error) => {
            // Best effort: the error that led here is the one to report.
            let _ = ws.delete(&root);
            Err(error)
        }
    }
}
