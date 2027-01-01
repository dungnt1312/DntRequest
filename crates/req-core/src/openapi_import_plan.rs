//! What an OpenAPI import would do, worked out without writing anything, so the user can look at it
//! and untick parts before `openapi_import::apply_plan`.

use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::{EnvVar, Environment};
use crate::folder_settings::FolderSettings;
use crate::imported_collection::new_collection_name;
use crate::item_path::ItemPath;
use crate::openapi_import_merge::merge;
use crate::openapi_import_state::{ImportState, ImportedOperation};
use crate::openapi_operations::{SpecContent, SpecOperation};
use crate::request_model::RequestDoc;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Environments and what the collection shares.
    Setup,
    Added,
    Changed,
    Removed,
    /// Imported before and deleted by the user since.
    Deleted,
}

pub(crate) enum Action {
    /// `seen`: the file as it was compared; a later edit is not overwritten.
    Write { operation: ImportedOperation, path: ItemPath, doc: Box<RequestDoc>, seen: Option<Box<RequestDoc>> },
    Trash { path: ItemPath, seen: Box<RequestDoc> },
    Shared(FolderSettings),
    Environment(Environment),
}

pub struct PlannedChange {
    pub kind: ChangeKind,
    /// HTTP method of a request, else empty.
    pub method: String,
    /// Where in the collection, or what is set up.
    pub title: String,
    pub details: Vec<String>,
    pub selected: bool,
    pub(crate) action: Action,
    /// The entry of the last import, kept when this change is not applied.
    pub(crate) before: Option<ImportedOperation>,
}

pub struct OpenApiPlan {
    pub api_title: String,
    pub collection: String,
    /// The collection exists and is brought up to date.
    pub is_update: bool,
    pub changes: Vec<PlannedChange>,
    pub unchanged: usize,
    /// What the file has that requests cannot show, and what needs a look.
    pub notes: Vec<String>,
    /// Goes into the state file whatever is selected.
    pub(crate) settled: Vec<ImportedOperation>,
    pub(crate) servers: Vec<(String, String)>,
    pub(crate) shared: FolderSettings,
}

impl OpenApiPlan {
    pub fn count(&self, kind: ChangeKind) -> usize {
        self.changes.iter().filter(|c| c.kind == kind).count()
    }
}

struct Planner<'a> {
    ws: &'a Workspace,
    root: ItemPath,
    old: ImportState,
    is_update: bool,
    /// Lower-case paths given to a request or folder of this import.
    taken: BTreeSet<String>,
    changes: Vec<PlannedChange>,
    settled: Vec<ImportedOperation>,
    unchanged: usize,
}

impl Planner<'_> {
    fn is_free(&self, path: &ItemPath) -> bool {
        !self.taken.contains(&path.as_str().to_lowercase()) && !(self.is_update && self.ws.exists(path))
    }

    fn new_path(&mut self, operation: &SpecOperation) -> Result<ItemPath> {
        let folder = operation.folder.as_deref().map_or_else(|| Ok(self.root.clone()), |name| self.root.join(name))?;
        let name = crate::postman_collection_import::free_name(&operation.name, |n| Ok(!self.is_free(&folder.join(n)?)))?;
        folder.join(&name)
    }

    fn operation(&mut self, spec: SpecOperation) -> Result<()> {
        let position = self.old.operations.iter().position(|known| known.is_same_as(spec.operation_id.as_deref(), &spec.method, &spec.path));
        let before = position.map(|at| self.old.operations.remove(at));
        let known = before.as_ref().and_then(|known| known.item_path(&self.root));
        let mine = known.as_ref().and_then(|path| self.ws.read_request(path).ok());
        let path = match known {
            Some(path) => path,
            None => self.new_path(&spec)?,
        };
        self.taken.insert(path.as_str().to_lowercase());
        let item = path.as_str()[self.root.as_str().len() + 1..].to_string();
        let operation = ImportedOperation { operation_id: spec.operation_id, method: spec.method, path: spec.path, item: item.clone(), generated: spec.doc };
        let new = operation.generated.clone();
        let (kind, doc, details) = match (&before, &mine) {
            (Some(before), Some(mine)) => {
                let merged = merge(&before.generated, &new, mine);
                if merged.doc == *mine {
                    self.unchanged += 1;
                    self.settled.push(operation);
                    return Ok(());
                }
                (ChangeKind::Changed, merged.doc, merged.details)
            }
            // The path is taken by a file that cannot be read: leave it alone.
            (Some(_), None) if self.ws.exists(&path) => {
                self.settled.extend(before);
                self.unchanged += 1;
                return Ok(());
            }
            (Some(_), None) => (ChangeKind::Deleted, new, vec!["You deleted or moved this request; tick to create it again".to_string()]),
            (None, _) => (ChangeKind::Added, new, Vec::new()),
        };
        self.changes.push(PlannedChange {
            kind,
            method: doc.method.clone(),
            title: item,
            details,
            selected: kind != ChangeKind::Deleted,
            action: Action::Write { operation, path, doc: Box::new(doc), seen: mine.map(Box::new) },
            before,
        });
        Ok(())
    }

    /// What the last import had and the file no longer has.
    fn removed(&mut self) {
        for before in std::mem::take(&mut self.old.operations) {
            let Some(path) = before.item_path(&self.root) else { continue };
            let Ok(mine) = self.ws.read_request(&path) else { continue };
            let edited = mine != before.generated;
            self.changes.push(PlannedChange {
                kind: ChangeKind::Removed,
                method: mine.method.clone(),
                title: before.item.clone(),
                details: vec![if edited { "No longer in the API; you edited it".into() } else { "No longer in the API".to_string() }],
                // Deleting is only done when asked for.
                selected: false,
                action: Action::Trash { path, seen: Box::new(mine) },
                before: Some(before),
            });
        }
    }

    fn setup(&mut self, title: String, details: Vec<String>, action: Action) {
        self.changes.push(PlannedChange { kind: ChangeKind::Setup, method: String::new(), title, details, selected: true, action, before: None });
    }

    fn shared(&mut self, new: &FolderSettings) -> Result<()> {
        let mine = if self.is_update { self.ws.read_folder_settings(&self.root)? } else { FolderSettings::default() };
        let old = self.old.shared.clone();
        let mut next = mine.clone();
        let mut details = Vec::new();
        if new.auth != old.auth && mine.auth == old.auth || !self.is_update {
            next.auth = new.auth.clone();
            details.push("Auth of the API".to_string());
        } else if new.auth != old.auth && mine.auth != new.auth {
            details.push("The API changed its auth; yours stays".to_string());
        }
        if mine.base_url.is_empty() {
            next.base_url = new.base_url.clone();
            details.push("Base URL {{base_url}}".to_string());
        }
        let added: Vec<_> = new.variables.iter().filter(|v| !mine.variables.iter().any(|m| m.key == v.key)).cloned().collect();
        if !added.is_empty() {
            details.push(format!("Path variables {}", added.iter().map(|v| v.key.as_str()).collect::<Vec<_>>().join(", ")));
            next.variables.extend(added);
        }
        if next != mine {
            self.setup("Collection settings".into(), details, Action::Shared(next));
        }
        Ok(())
    }

    fn environments(&mut self, spec: &SpecContent) -> Result<()> {
        let store = if self.is_update { Some(CollectionEnvironments::open(self.ws, self.root.as_str())?) } else { None };
        for (name, url) in &spec.servers {
            let known = match &store {
                Some(store) => store.find(name)?.map(|name| store.load(&name)).transpose()?,
                None => None,
            };
            let is_new = known.is_none();
            let mut environment = known.unwrap_or_else(|| Environment { name: name.clone(), ..Default::default() });
            let mut details = Vec::new();
            let old_url = self.old.servers.iter().find(|(known, _)| known == name).map(|(_, url)| url.clone());
            match environment.variables.iter_mut().find(|v| v.key.trim() == "base_url") {
                None => {
                    environment.variables.insert(0, EnvVar { secret: false, ..EnvVar::new("base_url", url.clone()) });
                    details.push(format!("base_url = {url}"));
                }
                // Only where the user kept what the last import wrote.
                Some(row) if row.value != *url && Some(&row.value) == old_url.as_ref() => {
                    row.value = url.clone();
                    details.push(format!("base_url = {url}"));
                }
                Some(_) => {}
            }
            let missing: Vec<&String> = spec.secrets.iter().filter(|s| !environment.variables.iter().any(|v| v.key.trim() == s.as_str())).collect();
            if !missing.is_empty() {
                details.push(format!("Secrets to fill in: {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
                environment.variables.extend(missing.into_iter().map(|name| EnvVar::new(name.clone(), "")));
            }
            if !details.is_empty() {
                let title = format!("{} {name}", if is_new { "New environment" } else { "Environment" });
                self.setup(title, details, Action::Environment(environment));
            }
        }
        Ok(())
    }
}

/// `into`: an existing collection to bring up to date, else a new one is planned.
pub(crate) fn plan(ws: &Workspace, spec: SpecContent, into: Option<&str>) -> Result<OpenApiPlan> {
    let (collection, old) = match into {
        Some(name) => {
            let name = ws.collection_name(name)?;
            let state = ImportState::read(ws, &name)?.with_context(|| format!("{name} was not imported from an OpenAPI file"))?;
            (name, state)
        }
        None => (new_collection_name(ws, &spec.title)?, ImportState::default()),
    };
    let root = ItemPath::parse(&collection)?;
    let mut planner = Planner { ws, root: root.clone(), old, is_update: into.is_some(), taken: BTreeSet::new(), changes: Vec::new(), settled: Vec::new(), unchanged: 0 };
    planner.shared(&spec.shared)?;
    planner.environments(&spec)?;
    // Folders first, so that no request takes the name of one.
    for folder in spec.operations.iter().filter_map(|o| o.folder.as_deref()) {
        planner.taken.insert(root.join(folder)?.as_str().to_lowercase());
    }
    for operation in spec.operations {
        planner.operation(operation)?;
    }
    planner.removed();
    Ok(OpenApiPlan {
        api_title: spec.title,
        collection,
        is_update: into.is_some(),
        changes: planner.changes,
        unchanged: planner.unchanged,
        notes: spec.notes,
        settled: planner.settled,
        servers: spec.servers,
        shared: spec.shared,
    })
}
