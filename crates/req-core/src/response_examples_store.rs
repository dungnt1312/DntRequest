//! Saved examples of a request: `<name>.examples/<label>.json` next to `<name>.req.json`. The
//! files live in the workspace (git, agents), so everything written or read here is masked
//! (`response_example_masking`).

use crate::app_paths::{now_ms, write_file_atomic};
use crate::captured_values::mask_kept;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::Environment;
use crate::folder_settings::Inherited;
use crate::http_request_sender::ResponseData;
use crate::item_path::ItemPath;
use crate::name_match::{fold, same_name};
use crate::request_model::{AuthConfig, RequestDoc};
use crate::response_example_masking::masked_example;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_substitution::substitute;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

pub(crate) const EXAMPLES_SUFFIX: &str = ".examples";
/// Of one request.
const MAX_EXAMPLES: usize = 100;
pub(crate) const MAX_NOTE_CHARS: usize = 2_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExampleResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    /// `None` for a body that is not text.
    pub body: Option<String>,
    pub truncated: bool,
    pub size_bytes: usize,
    /// 0 for one that was not saved from a send.
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResponseExample {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub saved_at_ms: u64,
    pub request: RequestDoc,
    pub response: ExampleResponse,
}

/// One row of a list of examples, masked.
#[derive(Clone, Debug, PartialEq)]
pub struct ExampleEntry {
    pub label: String,
    /// 0 = the file is damaged.
    pub status: u16,
    pub status_text: String,
    pub note: String,
}

/// `<folder>/<name>.examples` of the request at `request_file` without its `.req.json`.
pub(crate) fn examples_dir_of(item_folder: &Path) -> PathBuf {
    let mut dir = item_folder.as_os_str().to_os_string();
    dir.push(EXAMPLES_SUFFIX);
    dir.into()
}

/// Request and label of an example file, from its path relative to the workspace.
pub(crate) fn example_of_rel(rel: &str) -> Option<(&str, &str)> {
    let (dir, file) = rel.rsplit_once('/')?;
    Some((dir.strip_suffix(EXAMPLES_SUFFIX)?, file.strip_suffix(".json")?))
}

/// A folder that holds the examples of a request beside it, not items of the tree.
pub(crate) fn is_examples_dir(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(EXAMPLES_SUFFIX)) else { return false };
    dir.with_file_name(format!("{name}.req.json")).is_file()
        && std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().all(|e| e.file_type().is_ok_and(|t| t.is_file()) && !e.file_name().to_string_lossy().ends_with(".req.json"))
        })
}

/// A label is a plain file name.
fn checked_label(label: &str) -> Result<String> {
    let parsed = ItemPath::parse(label)?;
    ensure!(parsed.parent().is_none(), "an example name can't contain \"/\"");
    Ok(parsed.name().to_string())
}

fn examples_dir(ws: &Workspace, path: &ItemPath) -> Result<PathBuf> {
    ensure!(ws.request_file(path)?.is_file(), "no saved request at {path}");
    Ok(examples_dir_of(&ws.folder(path)?))
}

/// Every secret of the request's collection, in every environment, with its Basic pairs.
pub(crate) fn collection_mask(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<SecretSet> {
    let mut mask = SecretSet::default();
    if path.parent().is_none() {
        return Ok(mask);
    }
    let collection = path.collection();
    let inherited = Inherited::of_request(ws, path)?;
    let store = CollectionEnvironments::open(ws, collection)?;
    for name in store.list()? {
        let environment: Environment = store.load(&name)?;
        for var in environment.variables.iter().filter(|v| v.secret) {
            mask.add(var.key.trim(), &var.value);
        }
        if let AuthConfig::Basic { username, password } = &inherited.apply(doc).auth {
            let vars = inherited.scope(Some(&environment)).vars();
            mask.add_basic_pair(&substitute(username, &vars), &substitute(password, &vars));
        }
    }
    TrustedCollection::open(ws, collection)?.add_all_secrets(&mut mask);
    mask_kept(ws, &mut mask);
    Ok(mask)
}

/// Also the secrets of the other collections: an answer may hold any of them.
pub(crate) fn full_mask(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<SecretSet> {
    let mut mask = collection_mask(ws, path, doc)?;
    mask.merge(workspace_secrets(ws)?);
    Ok(mask)
}

/// The example as it may be stored, and its file relative to the workspace. Nothing is written.
pub(crate) fn planned_example(ws: &Workspace, path: &ItemPath, example: ResponseExample, mask: &SecretSet) -> Result<(String, ResponseExample)> {
    let label = checked_label(&example.label)?;
    if let Some(name) = mask.find(&label) {
        anyhow::bail!("the name of the example holds the value of the secret \"{name}\"; choose another one");
    }
    ensure!(example.note.chars().count() <= MAX_NOTE_CHARS, "the note is too long: at most {MAX_NOTE_CHARS} characters are possible");
    let dir = examples_dir(ws, path)?;
    ensure!(!dir.exists() || is_examples_dir(&dir), "{path}{EXAMPLES_SUFFIX} is a folder with other content");
    let labels = list_examples(ws, path)?;
    let known = labels.iter().any(|known| same_name(known, &label));
    ensure!(known || labels.len() < MAX_EXAMPLES, "{path} has {} examples; at most {MAX_EXAMPLES} are possible", labels.len());
    Ok((format!("{path}{EXAMPLES_SUFFIX}/{label}.json"), masked_example(ResponseExample { label, ..example }, mask)?))
}

/// Writes (or replaces) `example` and returns what was stored.
pub(crate) fn write_example(ws: &Workspace, path: &ItemPath, example: ResponseExample, mask: &SecretSet) -> Result<ResponseExample> {
    let (rel, example) = planned_example(ws, path, example, mask)?;
    let file = ws.root().join(rel);
    file.parent().map_or(Ok(()), std::fs::create_dir_all).with_context(|| format!("couldn't create the examples folder of {path}"))?;
    write_file_atomic(&file, serde_json::to_string_pretty(&example)?.as_bytes()).with_context(|| format!("couldn't save the example \"{}\"", example.label))?;
    bump_change_counter();
    Ok(example)
}

pub fn save_example(ws: &Workspace, path: &ItemPath, label: &str, doc: &RequestDoc, response: &ResponseData) -> Result<ResponseExample> {
    save_noted_example(ws, path, label, "", doc, response)
}

/// Writes (or replaces) an example of a real answer and returns what was stored.
pub fn save_noted_example(ws: &Workspace, path: &ItemPath, label: &str, note: &str, doc: &RequestDoc, response: &ResponseData) -> Result<ResponseExample> {
    let mask = full_mask(ws, path, doc)?;
    let example = ResponseExample {
        label: label.to_string(),
        note: note.trim().to_string(),
        saved_at_ms: now_ms(),
        request: doc.clone(),
        response: ExampleResponse {
            status: response.status,
            status_text: response.status_text.clone(),
            headers: response.headers.clone(),
            body: mask.readable_text(response).map(Cow::into_owned),
            truncated: response.file.is_some(),
            size_bytes: response.body_len(),
            elapsed_ms: response.elapsed_ms,
        },
    };
    write_example(ws, path, example, &mask)
}

/// Labels in name order.
pub fn list_examples(ws: &Workspace, path: &ItemPath) -> Result<Vec<String>> {
    let dir = examples_dir(ws, path)?;
    if !is_examples_dir(&dir) {
        return Ok(Vec::new());
    }
    let mut labels: Vec<String> = std::fs::read_dir(&dir)?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok()?.strip_suffix(".json").map(String::from))
        .collect();
    labels.sort_by_key(|label| label.to_lowercase());
    Ok(labels)
}

/// As stored, for a change that writes it again masked.
pub(crate) fn example_file(ws: &Workspace, path: &ItemPath, label: &str) -> Result<ResponseExample> {
    // The name as the file has it: Windows finds it in any case.
    let known = list_examples(ws, path)?.into_iter().find(|known| same_name(known, label.trim()));
    read_file(ws, path, known.as_deref().unwrap_or(label))
}

fn read_file(ws: &Workspace, path: &ItemPath, label: &str) -> Result<ResponseExample> {
    let label = checked_label(label)?;
    let file = examples_dir(ws, path)?.join(format!("{label}.json"));
    let text = std::fs::read_to_string(&file).map_err(|_| anyhow!("{path} has no example \"{label}\""))?;
    let example: ResponseExample = serde_json::from_str(&text).with_context(|| format!("the example \"{label}\" is damaged"))?;
    // The file may have been renamed outside of the app.
    Ok(ResponseExample { label, ..example })
}

/// The examples with what a list shows of them.
pub fn list_example_entries(ws: &Workspace, path: &ItemPath) -> Result<Vec<ExampleEntry>> {
    let labels = list_examples(ws, path)?;
    let mask = if labels.is_empty() { SecretSet::default() } else { workspace_secrets(ws)? };
    let entry = |label: String| match read_file(ws, path, &label) {
        Ok(example) => ExampleEntry { label, status: example.response.status, status_text: mask.mask(&example.response.status_text), note: mask.mask(&example.note) },
        Err(_) => ExampleEntry { label, status: 0, status_text: "damaged file".into(), note: String::new() },
    };
    Ok(labels.into_iter().map(entry).collect())
}

/// Masked again on the way out: a secret may have been added since, or the file edited.
pub fn read_example(ws: &Workspace, path: &ItemPath, label: &str) -> Result<ResponseExample> {
    let example = read_file(ws, path, label)?;
    let mask = full_mask(ws, path, &example.request)?;
    masked_example(example, &mask)
}

/// Another name and note for an example.
pub fn edit_example(ws: &Workspace, path: &ItemPath, label: &str, new_label: &str, note: &str) -> Result<ResponseExample> {
    let example = read_file(ws, path, label)?;
    let (old, new_label) = (example.label.clone(), checked_label(new_label)?);
    let taken = !same_name(&old, &new_label) && list_examples(ws, path)?.iter().any(|known| fold(known) == fold(&new_label));
    ensure!(!taken, "{path} already has an example \"{new_label}\"");
    let mask = full_mask(ws, path, &example.request)?;
    // Everything is checked before the file moves. The label inside follows the file name.
    let (rel, example) = planned_example(ws, path, ResponseExample { label: new_label, note: note.trim().to_string(), ..example }, &mask)?;
    let (from, to) = (examples_dir(ws, path)?.join(format!("{old}.json")), ws.root().join(rel));
    if from != to {
        std::fs::rename(&from, &to).with_context(|| format!("couldn't rename the example \"{old}\""))?;
    }
    write_file_atomic(&to, serde_json::to_string_pretty(&example)?.as_bytes()).with_context(|| format!("couldn't save the example \"{}\"", example.label))?;
    bump_change_counter();
    Ok(example)
}

pub fn delete_example(ws: &Workspace, path: &ItemPath, label: &str) -> Result<()> {
    let label = checked_label(label)?;
    let dir = examples_dir(ws, path)?;
    std::fs::remove_file(dir.join(format!("{label}.json"))).with_context(|| format!("couldn't delete the example \"{label}\""))?;
    // Fails, harmlessly, while other examples remain.
    let _ = std::fs::remove_dir(&dir);
    bump_change_counter();
    Ok(())
}
