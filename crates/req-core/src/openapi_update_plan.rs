//! Bringing a collection that came from an OpenAPI file up to date with a newer one, for an agent: the plan of the user's
//! own import (`openapi_import_plan`) with what it ticks by itself, as changes that can be reviewed and undone. Requests
//! the API no longer has are listed and stay. A secret never gets another value.

use crate::action_plan::request_change;
use crate::api_tool_environments::known_environment;
use crate::chat_change::{Change, read_rel};
use crate::chat_change_capture::missing_folders;
use crate::collection_settings::{CollectionSettings, SETTINGS_FILE};
use crate::environment_store::Environment;
use crate::folder_settings::FolderSettings;
use crate::import_file::{ImportFile, recognise_text};
use crate::import_source::ImportSource;
use crate::item_path::ItemPath;
use crate::openapi_import::plan_import;
use crate::openapi_import_plan::{Action, ChangeKind, PlannedChange};
use crate::openapi_import_state::{ImportState, STATE_FILE};
use crate::variable_edit::VariableEdit;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Default)]
pub(crate) struct OpenApiUpdate {
    pub collection: String,
    pub api_title: String,
    /// What the API was called at the last import, when that is something else.
    pub other_api: Option<String>,
    pub changes: Vec<Change>,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub unchanged: usize,
    /// No longer in the API.
    pub removed: Vec<String>,
    /// In the API, and deleted or moved here since the last import.
    pub deleted: Vec<String>,
    pub notes: Vec<String>,
    /// Settings of the collection afterwards, when they change.
    pub settings: Option<FolderSettings>,
    /// The environments that change or are new, as they are afterwards.
    pub environments: Vec<Environment>,
    /// Secrets that are new and have no value yet.
    pub empty_secrets: BTreeSet<String>,
    /// Everything the file brings in.
    pub written: Value,
}

/// The variables an existing environment gets, and what it does not get and why.
fn edits_of(known: &Environment, wanted: &Environment) -> (Vec<VariableEdit>, Vec<String>) {
    let (mut edits, mut notes) = (Vec::new(), Vec::new());
    for row in &wanted.variables {
        let key = row.key.trim().to_string();
        let edit = |value, secret| VariableEdit { key: key.clone(), value, secret: Some(secret), enabled: None, only_enabled: false, remove: false };
        match known.variables.iter().find(|v| v.key.trim() == key) {
            None if row.secret => edits.push(edit(None, true)),
            None => edits.push(edit(Some(row.value.clone()), false)),
            // What the plan takes over unchanged; in the review copy a secret looks empty.
            Some(old) if old.value == row.value || (old.secret && row.value.is_empty()) => {}
            Some(old) if old.secret => notes.push(format!("{key} of environment {} is a secret, so it keeps its value although the API has another one", known.name)),
            Some(_) => edits.push(edit(Some(row.value.clone()), false)),
        }
    }
    (edits, notes)
}

impl OpenApiUpdate {
    fn environment(&mut self, real: &Workspace, wanted: Environment) {
        let collection = self.collection.clone();
        let Some(known) = known_environment(real, &collection, &wanted.name) else {
            self.empty_secrets.extend(wanted.variables.iter().filter(|v| v.secret && v.value.is_empty()).map(|v| v.key.trim().to_string()));
            self.environments.push(wanted.clone());
            return self.changes.push(Change::NewEnvironment { collection, environment: wanted });
        };
        let (edits, notes) = edits_of(&known, &wanted);
        self.notes.extend(notes);
        self.empty_secrets.extend(edits.iter().filter(|edit| edit.value.is_none()).map(|edit| edit.key.clone()));
        if !edits.is_empty() {
            let mut after = known.clone();
            edits.iter().for_each(|edit| edit.apply(&mut after.variables));
            self.environments.push(after);
            self.changes.push(Change::Variables { collection, environment: known.name.clone(), edits, before: Some(known), after: None });
        }
    }

    fn settings(&mut self, definitions: &Workspace, shared: FolderSettings) -> Result<()> {
        let rel = format!("{}/{SETTINGS_FILE}", self.collection);
        let before = read_rel(definitions, &rel);
        let old: CollectionSettings = before.as_deref().map(|text| serde_json::from_str(text.trim_start_matches('\u{feff}'))).transpose().with_context(|| format!("{rel} is damaged"))?.unwrap_or_default();
        let after = serde_json::to_string_pretty(&CollectionSettings { shared: shared.clone(), ..old })?;
        self.changes.push(Change::File { rel, before, after: Some(after) });
        self.settings = Some(shared);
        Ok(())
    }

    /// Adds to `state` what the next update compares with.
    fn take(&mut self, real: &Workspace, definitions: &Workspace, change: PlannedChange, state: &mut ImportState) -> Result<()> {
        let PlannedChange { kind, title, selected, action, before, .. } = change;
        if !selected {
            let list = if kind == ChangeKind::Removed { &mut self.removed } else { &mut self.deleted };
            list.push(format!("{}/{title}", self.collection));
            // Offered again next time.
            state.operations.extend(before.or(if let Action::Write { operation, .. } = action { Some(operation) } else { None }));
            return Ok(());
        }
        match action {
            Action::Shared(settings) => self.settings(definitions, settings)?,
            Action::Environment(environment) => self.environment(real, environment),
            Action::Write { operation, path, doc, .. } => {
                let known: BTreeSet<String> = self.changes.iter().filter_map(|change| if let Change::Folder { rel, .. } = change { Some(rel.to_lowercase()) } else { None }).collect();
                let folders = missing_folders(definitions, &path, false).into_iter().filter(|rel| !known.contains(&rel.to_lowercase()));
                self.changes.extend(folders.map(|rel| Change::Folder { rel, implicit: true }));
                self.changes.push(request_change(definitions, &path, &doc)?);
                if kind == ChangeKind::Changed { &mut self.changed } else { &mut self.added }.push(path.to_string());
                state.operations.push(operation);
            }
            Action::Trash { .. } => bail!("an update deletes nothing"),
        }
        Ok(())
    }
}

/// Nothing is written. `definitions`: where the requests are, which in review mode is the review copy; `real`: the
/// workspace, with the environments.
pub(crate) fn plan_openapi_update(real: &Workspace, definitions: &Workspace, source: &ImportSource, collection: &str) -> Result<OpenApiUpdate> {
    let ImportFile::OpenApi(file) = recognise_text(&source.text, "update")? else { bail!("\"update\" needs an OpenAPI 3 or Swagger 2 description; anything else can only become a new collection") };
    let plan = plan_import(definitions, &file, Some(collection))?;
    source.limits.ensure_items_fit(plan.changes.len())?;
    let mut old = ImportState::read(definitions, &plan.collection)?.unwrap_or_default();
    let brought = plan.changes.iter().filter_map(|change| if let Action::Write { operation, .. } = &change.action { Some(operation) } else { None }).chain(&plan.settled).map(|operation| json!(operation));
    let mut update = OpenApiUpdate {
        collection: plan.collection.clone(),
        other_api: (old.title != plan.api_title).then(|| old.title.clone()),
        written: json!([plan.api_title, plan.servers, plan.shared, brought.collect::<Vec<Value>>()]),
        api_title: plan.api_title.clone(),
        unchanged: plan.unchanged,
        notes: plan.notes,
        ..Default::default()
    };
    let mut state = ImportState { title: plan.api_title, servers: plan.servers, shared: plan.shared, operations: plan.settled };
    // A new environment may become the default one, which is written into the settings too: they are put on top of that.
    let (environments, others): (Vec<_>, Vec<_>) = plan.changes.into_iter().partition(|change| matches!(change.action, Action::Environment(_)));
    environments.into_iter().chain(others).try_for_each(|change| update.take(real, definitions, change, &mut state))?;
    // In whatever order the last import left them.
    [&mut old, &mut state].into_iter().for_each(|state| state.operations.sort_by(|a, b| a.item.cmp(&b.item)));
    if state != old {
        let rel = format!("{}/{STATE_FILE}", update.collection);
        update.changes.push(Change::File { before: read_rel(definitions, &rel), after: Some(serde_json::to_string_pretty(&state)?), rel });
    }
    Ok(update)
}

impl OpenApiUpdate {
    pub fn root(&self) -> Result<ItemPath> {
        ItemPath::parse(&self.collection)
    }

    pub fn answer(&self) -> Value {
        let mut notes = self.notes.clone();
        if !self.removed.is_empty() {
            notes.push("the requests under \"no_longer_in_the_api\" are still there; ask the user before you delete one with delete_item".to_string());
        }
        let environments: Vec<&str> = self.environments.iter().map(|environment| environment.name.as_str()).collect();
        json!({
            "updated": true, "collection": self.collection, "format": "OpenAPI", "added": self.added, "changed": self.changed, "unchanged": self.unchanged,
            "no_longer_in_the_api": self.removed, "deleted_by_the_user": self.deleted, "environments_changed": environments, "secrets_without_a_value": self.empty_secrets, "notes": notes
        })
    }
}
