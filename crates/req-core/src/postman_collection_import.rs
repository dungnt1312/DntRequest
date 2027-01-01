//! Imports a Postman collection (v2.1, also v2.0) as a new top-level folder of the workspace:
//! folders and requests; auth and plain variables of the collection and its folders become what
//! they share (`collection.json`, `folder.json`), secret ones an environment of the collection. The
//! order of the file is written down as `order.json`.
//! Nothing that already exists is overwritten.

use crate::collection_environment_store::CollectionEnvironments;
use crate::default_environment_choice::ensure_default_environment;
use crate::environment_store::Environment;
use crate::folder_settings::FolderSettings;
use crate::import_size_limits::{count_postman_items, ensure_item_count};
use crate::item_path::ItemPath;
use crate::request_hooks::Hooks;
use crate::postman_collection_auth::map_auth;
use crate::postman_collection_request::{description_text, map_request};
use crate::postman_example_import::write_examples;
use crate::postman_script_notes::ScriptNotes;
use crate::postman_variables_import::{ImportedSecrets, unusable_names};
use crate::workspace_order::write_order;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use serde_json::Value;

/// Longest name taken from a collection; Windows paths are limited.
const MAX_NAME_CHARS: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct ImportSummary {
    pub collection: String,
    pub requests: usize,
    pub skipped: Vec<String>,
}

/// Any text as one valid `ItemPath` part.
pub(crate) fn safe_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .take(MAX_NAME_CHARS)
        .map(|c| if "<>:\"|?*\\/".contains(c) || c.is_control() { '-' } else { c })
        .collect();
    let mut cleaned = cleaned.trim().to_string();
    // `NAME~1` would be a Windows short name.
    while let Some(at) = cleaned.as_bytes().windows(2).position(|w| w[0] == b'~' && w[1].is_ascii_digit()) {
        cleaned.replace_range(at..=at, "-");
    }
    if cleaned.ends_with('.') {
        cleaned.pop();
        cleaned.push('-');
    }
    // Windows device names cannot be folders.
    let stem = cleaned.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if numbered || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || ["order.json", "folder.json", "collection.json"].contains(&cleaned.to_ascii_lowercase().as_str()) {
        cleaned.insert(0, '_');
    }
    if cleaned.is_empty() { fallback.to_string() } else { cleaned }
}

/// `name`, or `name (2)`, `name (3)`… until `taken` says it is free.
pub(crate) fn free_name(name: &str, taken: impl Fn(&str) -> Result<bool>) -> Result<String> {
    let mut candidate = name.to_string();
    let mut number = 1;
    while taken(&candidate)? {
        number += 1;
        candidate = format!("{name} ({number})");
    }
    Ok(candidate)
}

struct Importer<'a> {
    ws: &'a Workspace,
    requests: usize,
    skipped: Vec<String>,
    secrets: ImportedSecrets,
    scripts: ScriptNotes,
    /// Requests with saved responses.
    responses: Vec<(ItemPath, &'a Value)>,
}

impl<'a> Importer<'a> {
    /// What `owner` (the collection or a folder) hands down to its requests.
    fn shared(&mut self, owner: &Value, description: &Value, path: &ItemPath) -> Result<()> {
        let auth = map_auth(&owner["auth"], path.as_str(), &mut self.skipped);
        let settings = FolderSettings { auth: self.secrets.without_literals(auth), variables: self.secrets.sort(&owner["variable"]), hooks: self.imported_scripts(owner, path), docs: description_text(description), ..Default::default() };
        if settings != FolderSettings::default() {
            self.ws.write_folder_settings(path, &settings)?;
        }
        Ok(())
    }

    fn imported_scripts(&mut self, owner: &Value, path: &ItemPath) -> Hooks {
        Hooks { imported: self.scripts.take(owner, path.as_str(), &mut self.skipped), ..Default::default() }
    }

    fn items(&mut self, items: &'a [Value], folder: &ItemPath) -> Result<()> {
        let mut order = Vec::new();
        for item in items {
            let children = item["item"].as_array();
            let fallback = if children.is_some() { "folder" } else { "request" };
            let name = safe_name(item["name"].as_str().unwrap_or_default(), fallback);
            if children.is_none() && item["request"].is_null() {
                self.skipped.push(format!("{folder}/{name}: item has no request"));
                continue;
            }
            // A request and a folder must not share a path either.
            let name = free_name(&name, |n| Ok(self.ws.exists(&folder.join(n)?)))?;
            let path = folder.join(&name)?;
            match children {
                Some(children) => {
                    self.ws.create_folder(&path)?;
                    self.shared(item, &item["description"], &path)?;
                    self.items(children, &path)?;
                }
                None => {
                    let mut doc = map_request(&item["request"], path.as_str(), &mut self.skipped);
                    self.secrets.seal_request(&mut doc);
                    doc.hooks = self.imported_scripts(item, &path);
                    self.ws.write_request(&path, &doc).with_context(|| format!("couldn't write request {path}"))?;
                    self.requests += 1;
                    self.responses.push((path, &item["response"]));
                }
            }
            order.push(name);
        }
        if !order.is_empty() {
            write_order(&self.ws.folder(folder)?, &order).with_context(|| format!("couldn't save the order of {folder}"))?;
        }
        Ok(())
    }
}

pub fn import_postman_v21(json: &Value, ws: &Workspace) -> Result<ImportSummary> {
    let schema = json["info"]["schema"].as_str().unwrap_or_default();
    ensure!(schema.contains("v2.1") || schema.contains("v2.0"), "not a Postman v2.1 collection (info.schema is missing or wrong)");
    let items = json["item"].as_array().context("the collection has no item list")?;
    ensure_item_count(count_postman_items(&json["item"]))?;

    let name = safe_name(json["info"]["name"].as_str().unwrap_or_default(), "collection");
    // `environments/` is the store's own folder.
    let name = free_name(&name, |n| Ok(n.eq_ignore_ascii_case("environments") || n.eq_ignore_ascii_case(".trash") || ws.exists(&ItemPath::parse(n)?)))?;
    let root = ItemPath::parse(&name)?;
    ws.create_folder(&root)?;

    let mut importer = Importer { ws, requests: 0, skipped: Vec::new(), secrets: ImportedSecrets::default(), scripts: ScriptNotes::default(), responses: Vec::new() };
    importer.shared(json, &json["info"]["description"], &root)?;
    importer.items(items, &root)?;

    let variables = importer.secrets.0;
    importer.skipped.extend(unusable_names(variables.iter().map(|v| v.key.as_str())));
    if !variables.is_empty() {
        CollectionEnvironments::open(ws, &name)?.save(&Environment { name: name.clone(), variables, ..Default::default() })?;
        // Without it the shared auth would refer to variables nobody selected.
        ensure_default_environment(ws, &name, Some(&name))?;
    }
    write_examples(ws, &importer.responses, &mut importer.skipped);
    // First: it is a warning.
    let skipped = importer.scripts.line().into_iter().chain(importer.skipped).collect();
    Ok(ImportSummary { collection: name, requests: importer.requests, skipped })
}
