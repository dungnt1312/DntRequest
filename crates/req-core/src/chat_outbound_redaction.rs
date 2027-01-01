//! The last gate before anything goes to the LLM provider: every secret value of every collection
//! in the workspace is replaced by `{{name}}` in all message texts. Tool results are already masked
//! by the gateway; this also covers attachments, errors, typed text and request files.

use crate::captured_values::mask_kept;
use crate::collection_environment_store::CollectionEnvironments;
use crate::item_path::ItemPath;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use serde_json::Value;

/// All secrets of the workspace. Fails (so that nothing is sent) when a vault cannot be read.
pub fn workspace_secrets(ws: &Workspace) -> Result<SecretSet> {
    let mut set = SecretSet::default();
    mask_kept(ws, &mut set);
    // Not the whole tree, which reads every request: this runs several times in each call of an agent.
    for path in ws.collection_paths().context("couldn't list the collections to hide their secrets")? {
        add_secrets_of(ws, &path, &mut set)?;
    }
    Ok(set)
}

fn add_secrets_of(ws: &Workspace, path: &ItemPath, set: &mut SecretSet) -> Result<()> {
    let collection = path.as_str();
    // Without `collection.json` there is no vault, and opening one would create the file.
    if !ws.folder(path)?.join("collection.json").is_file() {
        return Ok(());
    }
    let trusted = TrustedCollection::open(ws, collection).with_context(|| format!("couldn't read the secrets of {collection}, so nothing was sent to the AI"))?;
    trusted.add_all_secrets(set);
    // An environment file that cannot be parsed still has its secrets in the vault (added above).
    let Ok(store) = CollectionEnvironments::of(ws, collection, trusted) else { return Ok(()) };
    for name in store.list().unwrap_or_default() {
        let Ok(environment) = store.load(&name) else { continue };
        for var in environment.variables.iter().filter(|v| v.secret && !v.key.trim().is_empty()) {
            set.add(var.key.trim(), &var.value);
        }
    }
    Ok(())
}

/// The first collection in whose secrets `find` finds the variable `name`. For the user, never for an agent. It reads
/// all collections whatever it finds, so that how long it takes says nothing.
pub(crate) fn collection_of_secret(ws: &Workspace, name: &str, find: impl Fn(&SecretSet) -> Option<String>) -> Option<String> {
    let mut first = None;
    for path in ws.collection_paths().ok()? {
        let mut set = SecretSet::default();
        let found = add_secrets_of(ws, &path, &mut set).is_ok() && find(&set).is_some_and(|found| found == name);
        first = first.or_else(|| found.then(|| path.as_str().to_string()));
    }
    first
}

/// The secrets of each collection by itself, of those that can be read.
pub(crate) fn secrets_by_collection(ws: &Workspace) -> Vec<(String, SecretSet)> {
    let of = |path: &ItemPath| {
        let mut set = SecretSet::default();
        add_secrets_of(ws, path, &mut set).is_ok().then(|| (path.as_str().to_string(), set))
    };
    ws.collection_paths().unwrap_or_default().iter().filter_map(of).collect()
}

/// Fields that carry the protocol, not text: a secret that happens to read like a role or a tool
/// name must not corrupt them. Image bytes are not text either.
const STRUCTURAL: [&str; 6] = ["role", "type", "id", "tool_call_id", "name", "image_url"];

fn redact_value(value: &mut Value, secrets: &SecretSet) {
    match value {
        Value::String(text) => *text = secrets.mask(text),
        Value::Array(items) => items.iter_mut().for_each(|v| redact_value(v, secrets)),
        Value::Object(map) => map.iter_mut().filter(|(key, _)| !STRUCTURAL.contains(&key.as_str())).for_each(|(_, v)| redact_value(v, secrets)),
        _ => {}
    }
}

/// Masks the `messages` of a Chat Completions request body. What the model itself wrote (its
/// answers and tool arguments) is masked only for values too long to guess: the provider has that
/// text already, and `{{pin}}` in place of one of its guesses would tell it which was right.
pub fn redact_messages(body: &mut Value, secrets: &SecretSet) {
    let long = secrets.guess_resistant();
    for message in body["messages"].as_array_mut().into_iter().flatten() {
        let own = message["role"] == "assistant";
        redact_value(message, if own { &long } else { secrets });
    }
}
