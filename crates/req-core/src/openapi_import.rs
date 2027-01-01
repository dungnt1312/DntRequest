//! OpenAPI 3.0 / 3.1 and Swagger 2.0 (JSON or YAML) into a collection: `read_spec` → `plan_import`
//! (nothing written yet, see `openapi_import_plan`) → `apply_plan`. Importing the same API again
//! updates its collection. Credentials are only ever named: their variables start empty.

use crate::collection_environment_store::CollectionEnvironments;
use crate::default_environment_choice::ensure_default_environment;
use crate::item_path::ItemPath;
use crate::openapi_document::{SpecDocument, is_openapi, parse_json_or_yaml};
use crate::openapi_import_plan::{Action, ChangeKind, OpenApiPlan, plan};
use crate::openapi_import_state::{ImportState, collections_of_api};
use crate::openapi_operations::read_operations;
use crate::workspace_store::Workspace;
use crate::workspace_trash::move_to_trash;
use anyhow::{Context, Result, ensure};
use serde_json::Value;

/// A file that was read and recognised; planning it again (other target) needs no second reading.
pub struct OpenApiFile(SpecDocument);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenApiImport {
    pub collection: String,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    /// Requests edited between preview and import; they were left alone.
    pub kept: Vec<String>,
}

pub fn read_spec(text: &str) -> Result<OpenApiFile> {
    from_json(parse_json_or_yaml(text)?)
}

pub(crate) fn from_json(json: Value) -> Result<OpenApiFile> {
    ensure!(is_openapi(&json), "not an OpenAPI 3 or Swagger 2.0 file");
    Ok(OpenApiFile(SpecDocument::new(json)?))
}

/// Collections an earlier import of the same API made.
pub fn earlier_imports(ws: &Workspace, file: &OpenApiFile) -> Result<Vec<String>> {
    collections_of_api(ws, &file.0.title())
}

pub fn plan_import(ws: &Workspace, file: &OpenApiFile, into: Option<&str>) -> Result<OpenApiPlan> {
    plan(ws, read_operations(&file.0), into)
}

/// Writes the selected changes. A request edited since the plan was made is left as it is.
pub fn apply_plan(ws: &Workspace, plan: OpenApiPlan) -> Result<OpenApiImport> {
    let root = ItemPath::parse(&plan.collection)?;
    if !plan.is_update {
        ensure!(!ws.exists(&root), "{root} was created meanwhile; open the file again");
        ws.create_folder(&root)?;
    }
    let mut done = OpenApiImport { collection: plan.collection.clone(), ..Default::default() };
    let mut state = ImportState { title: plan.api_title, servers: plan.servers, shared: plan.shared, operations: plan.settled };
    let mut first_environment = None;
    let result = plan.changes.into_iter().try_for_each(|change| -> Result<()> {
        if !change.selected {
            // Offered again next time; one that is new is then known as deleted.
            let entry = change.before.or(match change.action {
                Action::Write { operation, .. } => Some(operation),
                _ => None,
            });
            state.operations.extend(entry);
            return Ok(());
        }
        match change.action {
            Action::Shared(settings) => ws.write_folder_settings(&root, &settings)?,
            Action::Environment(environment) => {
                first_environment.get_or_insert(environment.name.clone());
                CollectionEnvironments::open(ws, root.as_str())?.save(&environment)?;
            }
            Action::Write { operation, path, doc, seen } => {
                let now = ws.read_request(&path).ok();
                if now.as_ref() != seen.as_deref() || (now.is_none() && ws.exists(&path)) {
                    done.kept.push(path.as_str().to_string());
                    state.operations.extend(change.before);
                    return Ok(());
                }
                ws.write_request(&path, &doc).with_context(|| format!("couldn't write request {path}"))?;
                *if change.kind == ChangeKind::Changed { &mut done.changed } else { &mut done.added } += 1;
                state.operations.push(operation);
            }
            Action::Trash { path, seen } => {
                if ws.read_request(&path).ok().as_ref() == Some(&*seen) {
                    move_to_trash(ws, &path)?;
                    done.removed += 1;
                } else {
                    done.kept.push(path.as_str().to_string());
                    state.operations.extend(change.before);
                }
            }
        }
        Ok(())
    });
    if let Err(error) = result {
        if !plan.is_update {
            // Best effort: half a collection helps nobody, and the first error is the one to report.
            let _ = ws.delete(&root);
        }
        return Err(error);
    }
    state.write(ws, root.as_str())?;
    if let Some(name) = first_environment {
        ensure_default_environment(ws, root.as_str(), Some(&name))?;
    }
    Ok(done)
}
