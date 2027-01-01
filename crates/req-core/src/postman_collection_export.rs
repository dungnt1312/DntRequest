//! A collection as a Postman v2.1 file to give away: folders, requests, auth and variables. Secrets
//! are listed by name with an empty value; a credential written straight into a request is replaced
//! by a variable, and whatever still equals a value of the vault is masked.

use crate::captured_values::mask_kept;
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::VariableSource;
use crate::folder_settings::{FolderSettings, Inherited};
use crate::item_path::ItemPath;
use crate::postman_collection_export_request::{auth_json, request_json};
use crate::postman_variables_import::ImportedSecrets;
use crate::request_hooks::Hooks;
use crate::request_model::{AuthConfig, RequestDoc};
use crate::response_example_masking::mask_json;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::{TreeNode, Workspace};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

pub struct PostmanExport {
    pub json: Value,
    pub requests: usize,
    /// What the file cannot carry, for the user.
    pub notes: Vec<String>,
}

struct Exporter<'a> {
    ws: &'a Workspace,
    mask: SecretSet,
    /// Credentials found in requests; only their names are written.
    found: ImportedSecrets,
    requests: usize,
    notes: Vec<String>,
}

impl Exporter<'_> {
    fn masked<T: serde::Serialize + serde::de::DeserializeOwned>(&self, value: &T) -> Result<T> {
        let mut json = serde_json::to_value(value)?;
        mask_json(&mut json, &self.mask);
        serde_json::from_value(json).context("couldn't mask the export")
    }

    /// What Postman's scripts can do is something else, and an imported one may hold a password.
    fn note_hooks(&mut self, path: &ItemPath, hooks: &Hooks) {
        for (left_out, what) in [(!hooks.is_empty(), "hooks"), (!hooks.imported.is_empty(), "imported scripts")] {
            if left_out {
                self.notes.push(format!("{path}: its {what} are not part of the file"));
            }
        }
    }

    /// Auth, variables and description of the collection or a folder, put into `item`.
    fn shared(&mut self, path: &ItemPath, item: &mut Value) -> Result<FolderSettings> {
        let mut settings = self.masked(&self.ws.read_folder_settings(path)?)?;
        self.note_hooks(path, &settings.hooks);
        settings.auth = self.found.without_literals(settings.auth);
        self.found.seal_rows(&mut settings.variables);
        // Collection level: "inherit" from nothing is the same as none.
        if let Some(auth) = auth_json(&settings.auth) {
            item["auth"] = auth;
        }
        if !settings.docs.is_empty() {
            // The one of the collection stands beside its name.
            let holder = if path.parent().is_none() { &mut item["info"] } else { item };
            holder["description"] = json!(settings.docs);
        }
        Ok(settings)
    }

    fn request(&mut self, path: &ItemPath) -> Result<Value> {
        let doc = self.ws.read_request(path)?;
        // Postman folders have no base URL and no headers: they are written into each request.
        let inherited = Inherited { auth: None, variables: Vec::new(), ..Inherited::of_request(self.ws, path)? };
        let full = inherited.apply(&RequestDoc { auth: AuthConfig::None, ..doc.clone() });
        let mut doc = self.masked(&RequestDoc { auth: doc.auth.clone(), ..full })?;
        self.found.seal_request(&mut doc);
        if !doc.settings.is_default() {
            self.notes.push(format!("{path}: its settings (timeout, redirects, TLS, proxy, cookies) are not part of the file"));
        }
        if !doc.captures.is_empty() || !doc.assertions.is_empty() {
            self.notes.push(format!("{path}: its captures and assertions are not part of the file"));
        }
        self.note_hooks(path, &doc.hooks);
        if doc.body.file_paths().iter().any(|file| !file.is_empty()) {
            self.notes.push(format!("{path}: the files of its body are named, not included"));
        }
        self.requests += 1;
        Ok(request_json(path.name(), &doc))
    }

    fn items(&mut self, nodes: &[TreeNode]) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for node in nodes {
            match node {
                TreeNode::Request { path, .. } if self.ws.is_websocket(path) => self.notes.push(format!("{path}: a WebSocket is not part of this format")),
                TreeNode::Request { path, .. } => match self.request(path) {
                    Ok(item) => out.push(item),
                    Err(error) => self.notes.push(format!("{path}: left out, {error:#}")),
                },
                TreeNode::Folder { path, children } => {
                    let mut item = json!({"name": path.name(), "item": []});
                    let settings = self.shared(path, &mut item)?;
                    item["item"] = Value::Array(self.items(children)?);
                    if !settings.variables.is_empty() {
                        item["variable"] = settings.variables.iter().map(|v| variable(&v.key, &v.value, false, v.enabled)).collect();
                    }
                    out.push(item);
                }
            }
        }
        Ok(out)
    }
}

fn variable(key: &str, value: &str, secret: bool, enabled: bool) -> Value {
    let mut row = json!({"key": key, "value": if secret { "" } else { value }, "type": if secret { "secret" } else { "string" }});
    if !enabled {
        row["disabled"] = json!(true);
    }
    row
}

/// `environment`: whose variables become those of the file.
pub fn export_postman_v21(ws: &Workspace, collection: &str, environment: Option<&str>) -> Result<PostmanExport> {
    let name = ws.collection_name(collection)?;
    let root = ItemPath::parse(&name)?;
    let children = ws.tree()?.into_iter().find_map(|node| match node {
        TreeNode::Folder { path, children } if path == root => Some(children),
        _ => None,
    });
    let mut mask = SecretSet::default();
    TrustedCollection::open(ws, &name)?.add_all_secrets(&mut mask);
    // Values a run captured, and tokens replaced since.
    mask_kept(ws, &mut mask);
    let variables = match environment {
        Some(environment) => CollectionEnvironments::open(ws, &name)?.load(environment)?.variables,
        None => Vec::new(),
    };
    let known: BTreeSet<String> = variables.iter().map(|v| v.key.trim().to_string()).collect();
    let mut exporter = Exporter { ws, mask, found: ImportedSecrets(Vec::new(), known), requests: 0, notes: Vec::new() };

    let mut json = json!({"info": {"name": name, "schema": SCHEMA}, "item": []});
    let shared = exporter.shared(&root, &mut json)?;
    json["item"] = Value::Array(exporter.items(&children.with_context(|| format!("collection not found: {name}"))?)?);

    let mut rows: Vec<Value> = shared.variables.iter().map(|v| variable(&v.key, &v.value, false, v.enabled)).collect();
    for var in variables.iter().filter(|v| !v.key.trim().is_empty()) {
        let key = var.key.trim();
        // The collection's own variable wins in requests, so it is the one to keep.
        if !shared.variables.iter().any(|s| s.enabled && s.key.trim() == key) {
            rows.push(variable(key, &exporter.mask.mask(&var.value), var.secret, var.enabled));
            if var.source == VariableSource::Command {
                exporter.notes.push(format!("{key}: its value comes from a command on this computer, so the variable is empty in the file"));
            }
        }
    }
    let replaced: Vec<String> = exporter.found.0.iter().map(|v| v.key.clone()).collect();
    rows.extend(replaced.iter().map(|key| variable(key, "", true, true)));
    if !rows.is_empty() {
        json["variable"] = Value::Array(rows);
    }
    let mut notes = exporter.notes;
    if !replaced.is_empty() {
        notes.insert(0, format!("Credentials written into requests were replaced by variables: {}", replaced.join(", ")));
    }
    // Names of items and variables too.
    mask_json(&mut json, &exporter.mask);
    Ok(PostmanExport { json, requests: exporter.requests, notes })
}
