//! Imports a Postman environment file (`*.postman_environment.json`, also exported globals) as an
//! environment of an existing collection. Every variable is secret until the user says otherwise,
//! so all values go to the vault and the workspace file holds names only.

use crate::collection_environment_store::CollectionEnvironments;
use crate::default_environment_choice::default_to_first_environment;
use crate::environment_store::{EnvVar, Environment};
use crate::item_path::ItemPath;
use crate::postman_collection_import::{free_name, safe_name};
use crate::postman_variables_import::variable_rows;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct EnvironmentImport {
    pub collection: String,
    pub environment: String,
    pub variables: usize,
    /// Names the collection itself defines too: its value wins in requests.
    pub hidden: Vec<String>,
}

/// Whether `json` is an exported environment (and not a collection).
pub fn is_postman_environment(json: &Value) -> bool {
    json["values"].is_array() && json["info"].is_null()
}

/// The name in the file, for the import dialog.
pub fn postman_environment_name(json: &Value) -> String {
    safe_name(json["name"].as_str().unwrap_or_default(), "imported")
}

/// Never overwrites: a taken name gets a number.
pub fn import_postman_environment(json: &Value, ws: &Workspace, collection: &str) -> Result<EnvironmentImport> {
    ensure!(is_postman_environment(json), "not a Postman environment (it has no list of values)");
    let store = CollectionEnvironments::open(ws, collection)?;
    let name = free_name(&postman_environment_name(json), |n| Ok(store.find(n)?.is_some()))?;
    let variables: Vec<EnvVar> = variable_rows(&json["values"]).into_iter().map(|(row, _)| row).collect();
    let shared = ws.read_folder_settings(&ItemPath::parse(collection)?)?.variables;
    let hidden = variables.iter().filter(|v| shared.iter().any(|s| s.enabled && s.key.trim() == v.key)).map(|v| v.key.clone()).collect();
    let count = variables.len();
    store.save(&Environment { name: name.clone(), variables, ..Default::default() }).with_context(|| format!("couldn't save environment {name}"))?;
    default_to_first_environment(ws, collection, &name)?;
    Ok(EnvironmentImport { collection: collection.to_string(), environment: name, variables: count, hidden })
}
