//! What `import_collection` makes of a Postman environment file: one new environment of a collection that exists, every
//! value of it a secret, as in the user's own import. The agent hears names only, and never whether a value was known: so
//! the values are no guesses, while everything else in the file is checked like any argument.

use crate::action_summary::name_list;
use crate::agent_call_trail::AgentCall;
use crate::api_tool_import_collection::IMPORT_COLLECTION;
use crate::chat_change::Change;
use crate::chat_outbound_redaction::{collection_of_secret, workspace_secrets};
use crate::chat_staging_workspace::StagingWorkspace;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_variable_write::ensure_protectable;
use crate::environment_store::{EnvVar, Environment};
use crate::import_text_plan::PlannedImport;
use crate::item_path::ItemPath;
use crate::postman_collection_import::free_name;
use crate::postman_environment_import::{is_postman_environment, postman_environment_name};
use crate::postman_variables_import::variable_rows;
use crate::secret_mask::MIN_MASKED_SECRET;
use crate::staged_environments::StagedEnvironments;
use crate::variable_substitution::{is_reserved_name, is_variable_name};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use serde_json::Value;

/// Format of `PlannedImport`.
pub(crate) const POSTMAN_ENVIRONMENT: &str = "Postman environment";

fn environment_of_text(text: &str) -> Option<Value> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok().filter(is_postman_environment)
}

/// Rows that can be secrets, and what was left out, by name.
fn usable(rows: Vec<EnvVar>) -> (Vec<EnvVar>, Vec<String>) {
    let (mut kept, mut short, mut taken, mut unusable) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for row in rows {
        let list = match () {
            _ if is_reserved_name(&row.key) => &mut taken,
            _ if !is_variable_name(&row.key) => &mut unusable,
            _ if ensure_protectable(&row.key, &row.value).is_err() => &mut short,
            _ => &mut kept,
        };
        list.push(row);
    }
    let note = |rows: Vec<EnvVar>, why: String| (!rows.is_empty()).then(|| format!("left out, {why}: {}", rows.iter().map(|row| row.key.escape_debug().to_string()).collect::<Vec<_>>().join(", ")));
    let notes = [
        note(short, format!("because a secret needs at least {MIN_MASKED_SECRET} characters")),
        note(taken, "because the app fills in this name itself".into()),
        note(unusable, "because this cannot be the name of a variable".into()),
    ];
    (kept, notes.into_iter().flatten().collect())
}

/// `None` when `text` is no Postman environment. Nothing of `ws` changes. The new environment has a name that is free
/// there, and becomes the default one only when the collection has no other.
pub(crate) fn plan_environment(ws: &Workspace, text: &str, collection: Option<&str>, staged: &StagedEnvironments) -> Result<Option<PlannedImport>> {
    let Some(json) = environment_of_text(text) else { return Ok(None) };
    let collection = collection.context("this is a Postman environment: say with \"collection\" which existing collection gets it")?;
    let collection = ws.collection_name(collection)?;
    let real = CollectionEnvironments::open(ws, &collection)?;
    // One whose file is gone still has its secrets in the vault: they are not for this one.
    let name = free_name(&postman_environment_name(&json), |name| Ok(real.find(name)?.is_some() || real.trusted.current()?.has_environment(name) || staged.name_of(&collection, name).is_some()))?;
    let (variables, mut notes) = usable(variable_rows(&json["values"]).into_iter().map(|(row, _)| row).collect());
    let empty: Vec<&str> = variables.iter().filter(|row| row.value.is_empty()).map(|row| row.key.as_str()).collect();
    if !empty.is_empty() {
        notes.push(format!("without a value in the file, for the user to fill in: {}", empty.join(", ")));
    }
    let shared = ws.read_folder_settings(&ItemPath::parse(&collection)?)?.variables;
    let hidden: Vec<&str> = variables.iter().map(|row| row.key.as_str()).filter(|key| shared.iter().any(|row| row.enabled && row.key.trim() == *key)).collect();
    if !hidden.is_empty() {
        notes.push(format!("also a variable of the collection itself: {}", hidden.join(", ")));
    }
    let made = StagingWorkspace::empty_beside(ws)?;
    let store = CollectionEnvironments::open(&made.workspace, &collection)?;
    store.save(&Environment { name: name.clone(), variables, ..Default::default() })?;
    let changes = vec![Change::NewEnvironment { collection: collection.clone(), environment: store.load(&name)? }];
    Ok(Some(PlannedImport { format: POSTMAN_ENVIRONMENT, collection, changes, notes, made }))
}

/// "dev in shop: 3 secrets: a, b, c"
pub(crate) fn environment_text(import: &PlannedImport) -> String {
    let names: Vec<&str> = import.environments().map(|environment| environment.name.as_str()).collect();
    format!("{} of collection {}, from a {}", name_list(names), import.collection, import.format)
}

/// The arguments the gate looks at: for a Postman environment without the values it stores. Their number, form and
/// place are still there.
pub(crate) fn without_stored_values(name: &str, args: &Value) -> Option<(Value, Vec<String>)> {
    let mut json = args["text"].as_str().filter(|_| name == IMPORT_COLLECTION).and_then(environment_of_text)?;
    let mut values = Vec::new();
    for row in json["values"].as_array_mut()? {
        // Anything but plain text is looked at like the rest.
        if let Some(Value::String(value)) = row.get_mut("value") {
            values.push(std::mem::take(value));
        }
    }
    let mut checked = args.clone();
    checked["text"] = json;
    Some((checked, values))
}

/// For the user's list of what agents did: one value was a secret already. The agent gets the same answer as ever.
pub(crate) fn note_known_values(ws: &Workspace, call: &AgentCall, values: &[String]) {
    let Ok(secrets) = workspace_secrets(ws) else { return };
    if let Some((value, (name, _))) = values.iter().find_map(|value| Some((value, secrets.find_stored(value).ok()??))) {
        let collection = collection_of_secret(ws, &name, |secrets| Some(secrets.find_stored(value).ok()??.0));
        call.note_known_value(&name, collection.as_deref());
    }
}
