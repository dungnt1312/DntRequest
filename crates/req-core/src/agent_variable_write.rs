//! The variables an agent sets, changes or removes, with what has to outlive the old ones: their values may still stand
//! in requests and answers, and a response field that filled a secret stays hidden when the secret is gone.

use crate::captured_values::{keep_fields_of_removed, keep_replaced_secret};
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::Environment;
use crate::variable_edit::VariableEdit;
use crate::workspace_store::Workspace;
use anyhow::Result;

/// `before`: what is known of the environment now. Returns its listed name and whether it was created.
pub(crate) fn write_variables(ws: &Workspace, collection: &str, environment: &str, edits: &[VariableEdit], before: Option<&Environment>) -> Result<(String, bool)> {
    let done = CollectionEnvironments::open(ws, collection)?.set_variables(environment, edits)?;
    edits.iter().for_each(|edit| keep_replaced_secret(ws, collection, before, &edit.key));
    let was_secret = |key: &str| before.is_some_and(|env| env.variables.iter().any(|v| v.secret && v.key.trim() == key));
    let removed: Vec<String> = edits.iter().filter(|edit| edit.remove && was_secret(&edit.key)).map(|edit| edit.key.clone()).collect();
    keep_fields_of_removed(ws, collection, &removed)?;
    Ok(done)
}