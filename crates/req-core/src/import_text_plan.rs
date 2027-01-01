//! What importing a text would write, worked out by the app's own importers in an empty throw-away workspace. Its files and
//! environments become changes like those of every other write tool, so the question, the review, undo and
//! "all or nothing" are the same code.

use crate::api_tool_items::INSECURE_IGNORED;
use crate::chat_change::Change;
use crate::chat_staging_workspace::StagingWorkspace;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::SETTINGS_FILE;
use crate::curl_command::parse_curl;
use crate::folder_settings::FOLDER_FILE;
use crate::import_file::{ForeignCollection, ImportFile, import_foreign, recognise_text};
use crate::import_source::{ImportLimits, ImportSource};
use crate::imported_collection::{ImportedCollection, ImportedItem};
use crate::openapi_import::{apply_plan, plan_import};
use crate::postman_environment_plan::{POSTMAN_ENVIRONMENT, plan_environment};
use crate::request_model::RequestDoc;
use crate::response_examples_store::example_of_rel;
use crate::staged_environments::StagedEnvironments;
use crate::workspace_store::{ENVIRONMENTS_DIR, REQUEST_SUFFIX, Workspace};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::path::Path;

pub(crate) struct PlannedImport {
    pub format: &'static str,
    pub collection: String,
    pub changes: Vec<Change>,
    /// What was left out and what needs a look.
    pub notes: Vec<String>,
    /// Has the new collection and nothing else.
    pub made: StagingWorkspace,
}

fn starts_command(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or_default();
    first == "curl" || first.eq_ignore_ascii_case("curl.exe")
}

/// The cURL commands of a text, one after the other. A line that starts with `curl` inside a quoted body starts none: what
/// came before it is not whole.
fn curl_commands(text: &str) -> Vec<String> {
    let mut commands: Vec<String> = Vec::new();
    for line in text.lines() {
        match commands.last_mut() {
            Some(last) if !(starts_command(line) && !last.trim_end().ends_with(['\\', '^', '`']) && parse_curl(last).is_ok()) => {
                last.push('\n');
                last.push_str(line);
            }
            _ if starts_command(line) => commands.push(line.to_string()),
            _ => {}
        }
    }
    commands
}

fn read_curl(text: &str, name: &str) -> Result<ImportedCollection> {
    let mut skipped = Vec::new();
    let mut items = Vec::new();
    for (at, command) in curl_commands(text).iter().enumerate() {
        let mut doc = parse_curl(command.trim()).with_context(|| format!("cURL command {}", at + 1))?;
        if !doc.settings.verify_tls {
            doc.settings.verify_tls = true;
            skipped.push(format!("command {}: {INSECURE_IGNORED}", at + 1));
        }
        let address = doc.url.split_once("://").map_or(doc.url.as_str(), |(_, rest)| rest);
        let path = address.split(['?', '#']).next().unwrap_or_default().split_once('/').map_or("", |(_, path)| path);
        items.push(ImportedItem::Request { name: format!("{} {path}", doc.method).trim().to_string(), doc: Box::new(doc) });
    }
    Ok(ImportedCollection { name: name.to_string(), items, skipped, ..Default::default() })
}

/// (format, name of the new collection, notes)
fn import_into(ws: &Workspace, text: &str, limits: ImportLimits, name: Option<&str>) -> Result<(&'static str, String, Vec<String>)> {
    let first = text.trim_start_matches('\u{feff}').lines().find(|line| !line.trim().is_empty() && !line.starts_with('#')).unwrap_or_default();
    let file = if starts_command(first) {
        ImportFile::Collection(ForeignCollection::read("cURL", read_curl(text, name.unwrap_or("cURL import"))?))
    } else {
        recognise_text(text, name.unwrap_or("import"))?
    };
    match file {
        // Read by `plan_environment`.
        ImportFile::PostmanEnvironment(_) => bail!("this is a Postman environment, not a collection"),
        ImportFile::OpenApi(file) => {
            let mut plan = plan_import(ws, &file, None)?;
            limits.ensure_items_fit(plan.changes.len())?;
            let notes = std::mem::take(&mut plan.notes);
            Ok(("OpenAPI", apply_plan(ws, plan)?.collection, notes))
        }
        ImportFile::Collection(foreign) => {
            limits.ensure_items_fit(foreign.count())?;
            let format = foreign.format();
            let done = import_foreign(ws, foreign)?;
            Ok((format, done.collection, done.skipped))
        }
    }
}

/// The folders and files below `rel`, a folder before what is in it. Environments are left out: their secrets are not in
/// the file.
fn collect(root: &Path, rel: &str, changes: &mut Vec<Change>) -> Result<()> {
    let mut entries = std::fs::read_dir(root.join(rel))?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let inner = format!("{rel}/{}", name.to_string_lossy());
        if !entry.file_type()?.is_dir() {
            changes.push(Change::File { before: None, after: Some(std::fs::read_to_string(entry.path())?), rel: inner });
            continue;
        }
        changes.push(Change::Folder { rel: inner.clone(), implicit: true });
        if !(name == ENVIRONMENTS_DIR && !rel.contains('/')) {
            collect(root, &inner, changes)?;
        }
    }
    Ok(())
}

/// Nothing of `ws` changes. The new collection has a name that is free there. `into`: the collection that gets a Postman
/// environment, and for nothing else. `staged`: environments whose names are taken as well.
pub(crate) fn plan_text_import(ws: &Workspace, source: &ImportSource, name: Option<&str>, into: Option<&str>, staged: &StagedEnvironments) -> Result<PlannedImport> {
    let text = source.text.as_str();
    if let Some(planned) = plan_environment(ws, text, into, staged)? {
        return Ok(planned);
    }
    ensure!(into.is_none(), "\"collection\" is for a Postman environment only: anything else becomes a new collection");
    let made = StagingWorkspace::empty_beside(ws)?;
    let (format, collection, notes) = import_into(&made.workspace, text, source.limits, name)?;
    let mut changes = vec![Change::Folder { rel: collection.clone(), implicit: false }];
    collect(made.workspace.root(), &collection, &mut changes)?;
    let environments = CollectionEnvironments::open(&made.workspace, &collection)?;
    for name in environments.list()? {
        changes.push(Change::NewEnvironment { collection: collection.clone(), environment: environments.load(&name)? });
    }
    Ok(PlannedImport { format, collection, changes, notes, made })
}

impl PlannedImport {
    /// Path and content of the new requests.
    pub fn requests(&self) -> Vec<(&str, RequestDoc)> {
        let request = |change: &Change| match change {
            Change::File { rel, after: Some(text), .. } => Some((rel.strip_suffix(REQUEST_SUFFIX)?.len(), serde_json::from_str(text).ok()?)),
            _ => None,
        };
        self.changes.iter().filter_map(|change| request(change).zip(change.rel())).map(|((length, doc), rel)| (&rel[..length], doc)).collect()
    }

    /// Names of the variables whose value goes to the vault.
    pub fn secret_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.environments().flat_map(|environment| &environment.variables).filter(|v| v.secret && !v.value.is_empty()).map(|v| v.key.trim()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    pub fn environments(&self) -> impl Iterator<Item = &crate::environment_store::Environment> {
        self.changes.iter().filter_map(|change| if let Change::NewEnvironment { environment, .. } = change { Some(environment) } else { None })
    }

    /// One new environment of a collection that is there already.
    pub fn is_environment(&self) -> bool {
        self.format == POSTMAN_ENVIRONMENT
    }

    /// Every text it would write, with escapes undone: a reader can put a value together that no part of the text shows.
    /// Without the values of a Postman environment, which are secrets all of them and no guesses.
    pub fn written(&self) -> Value {
        // Numbers and ids the app made up are no part of the text, and could by chance look like a short secret.
        let made_up = |rel: &str| rel.rsplit('/').next().is_some_and(|name| name != SETTINGS_FILE && name != FOLDER_FILE) && !rel.ends_with(REQUEST_SUFFIX) && example_of_rel(rel).is_none();
        let files = self.changes.iter().filter_map(|change| match change {
            Change::File { rel, after: Some(text), .. } if !made_up(rel) => {
                let mut file: Value = serde_json::from_str(text).ok()?;
                file.as_object_mut()?.retain(|key, _| key != "id" && key != "saved_at_ms");
                Some(file)
            }
            _ => None,
        });
        let values = self.environments().filter(|_| !self.is_environment()).flat_map(|environment| environment.variables.iter().map(|v| json!(v.value)));
        files.chain(values).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::curl_commands;

    #[test]
    fn commands_are_split_where_one_is_whole() {
        let text = "# two of them\ncurl https://a.test \\\n  -H 'A: b'\n\ncurl https://b.test -d 'x\ncurl y'\ncurl.exe https://c.test";
        let commands = curl_commands(text);
        assert_eq!(commands.len(), 3, "{commands:?}");
        assert!(commands[1].contains("curl y'"));
        assert!(curl_commands("nothing").is_empty());
    }
}
