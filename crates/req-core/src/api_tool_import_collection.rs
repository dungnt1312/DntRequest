//! `import_collection`: a text the agent has, or a file in a collection folder (Postman, OpenAPI, cURL and what else the app
//! imports) as a new collection, a Postman environment as a new environment of one that exists, or an OpenAPI
//! description as an update of the collection that came from it.

use crate::action_summary::{ActionSummary, SummaryPlace, SummaryWriter};
use crate::action_summary_import::describe_import;
use crate::action_summary_openapi_update::describe_update;
use crate::agent_written_addresses::noting_agent_hosts;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str};
use crate::chat_change::{Change, apply_together};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::import_source::{ImportSource, shortened};
use crate::import_text_plan::{PlannedImport, plan_text_import};
use crate::openapi_update_plan::{OpenApiUpdate, plan_openapi_update};
use crate::project_ref::ProjectKey;
use crate::secret_mask::SecretSet;
use crate::workspace_store::Workspace;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) const IMPORT_COLLECTION: &str = "import_collection";

/// What one call would do.
pub(crate) enum ImportCall {
    New(Box<PlannedImport>),
    Update(Box<OpenApiUpdate>),
}

impl ImportCall {
    /// Nothing is written.
    pub fn plan(ctx: &ToolContext, args: &Value) -> Result<Self> {
        Self::plan_with_definitions(ctx, &ctx.workspace, args)
    }

    /// `definitions`: where the requests to update are, which in review mode is the review copy.
    pub fn plan_with_definitions(ctx: &ToolContext, definitions: &Workspace, args: &Value) -> Result<Self> {
        let given = |key: &str| anyhow::Ok(optional_str(args, key)?.map(str::trim).filter(|text| !text.is_empty()));
        let (name, into, update) = (given("name")?, given("collection")?, given("update")?);
        let source = ImportSource::of(ctx, args)?;
        let Some(update) = update else { return Ok(Self::New(Box::new(plan_text_import(&ctx.workspace, &source, name, into, &ctx.agent.staged)?))) };
        ensure!(name.is_none() && into.is_none(), "\"update\" stands alone: the collection it names keeps its name");
        Ok(Self::Update(Box::new(plan_openapi_update(&ctx.workspace, definitions, &source, update)?)))
    }

    pub fn into_changes(self) -> Vec<Change> {
        match self {
            Self::New(import) => import.changes,
            Self::Update(update) => update.changes,
        }
    }

    /// Every text the call brings into the workspace, as the readers understood it.
    pub fn written(&self) -> Value {
        match self {
            Self::New(import) => import.written(),
            Self::Update(update) => update.written.clone(),
        }
    }

    /// Words for the user. `mask`: the secrets of the workspace; those of the import are added.
    pub fn summary(&self, ctx: &ToolContext, definitions: &Workspace, mask: &SecretSet, args: &Value) -> Result<ActionSummary> {
        let mut mask = mask.clone();
        let project = ProjectKey::of(&ctx.workspace);
        // A file can change between the question and the answer.
        let text = if args["file"].is_string() { ImportSource::of(ctx, args)?.text } else { String::new() };
        let args = args.to_string();
        let mut state: Vec<Vec<u8>> = [project.as_str(), args.as_str(), text.as_str()].map(|part| part.as_bytes().to_vec()).to_vec();
        let mut w = match self {
            Self::New(import) => {
                mask.merge(workspace_secrets(&import.made.workspace)?);
                // The name it gets is all that depends on the workspace.
                state.push(import.collection.as_bytes().to_vec());
                let mut w = SummaryWriter::new(&mask);
                describe_import(&mut w, SummaryPlace { ws: &import.made.workspace, mask: &mask, environments: &ctx.environments }, import);
                w
            }
            Self::Update(update) => {
                state.extend(update.changes.iter().map(|change| based_on(change).into_bytes()));
                let mut w = SummaryWriter::new(&mask);
                describe_update(&mut w, SummaryPlace { ws: definitions, mask: &mask, environments: &ctx.environments }, &ctx.workspace, update);
                w
            }
        };
        if matches!(self, Self::Update(update) if update.changes.is_empty()) {
            w.say("Changes", "nothing: all of it is there already");
        }
        Ok(w.finish(&state.iter().map(Vec::as_slice).collect::<Vec<_>>()))
    }

    fn answer(&self, args: &Value) -> Value {
        let answer = match self {
            Self::Update(update) => update.answer(),
            Self::New(import) => {
                let requests: Vec<Value> = import.requests().iter().map(|(path, doc)| json!({"path": path, "method": doc.method, "url": doc.url})).collect();
                let environments: Vec<&str> = import.environments().map(|environment| environment.name.as_str()).collect();
                json!({"imported": true, "collection": import.collection, "format": import.format, "requests": requests, "environments": environments, "secrets_stored": import.secret_names(), "notes": import.notes})
            }
        };
        shortened(args, answer)
    }
}

/// What was there before the change; only its hash is kept.
fn based_on(change: &Change) -> String {
    match change {
        Change::File { rel, before, .. } => format!("{rel} {before:?}"),
        Change::Variables { environment, before, .. } => format!("{environment} {}", serde_json::to_string(before).unwrap_or_default()),
        Change::NewEnvironment { environment, .. } => format!("new {}", environment.name),
        Change::Folder { rel, .. } => rel.clone(),
        _ => String::new(),
    }
}

/// Plans an update against the review copy `definitions` and puts it there, for later calls of the turn. Its environments
/// wait for the user: the copy has no vault.
pub(crate) fn stage_update(ctx: &ToolContext, definitions: &Workspace, args: &Value) -> Result<(Value, Vec<Change>)> {
    let call = ImportCall::plan_with_definitions(ctx, definitions, args)?;
    ctx.agent.note_summary(&call.summary(ctx, definitions, &workspace_secrets(&ctx.workspace)?, args)?);
    let answer = call.answer(args);
    let changes = call.into_changes();
    let mut files: Vec<Change> = changes.iter().filter(|change| matches!(change, Change::File { .. } | Change::Folder { .. })).cloned().collect();
    apply_together(&mut files, definitions)?;
    Ok((answer, changes))
}

/// Does it, and tells what was changed.
pub(crate) fn import_collection(ctx: &ToolContext, args: &Value) -> Result<(Value, Vec<Change>)> {
    let ws = &ctx.workspace;
    let call = ImportCall::plan(ctx, args)?;
    if ctx.agent.summary().is_none() {
        // Only here is the import known as a whole.
        ctx.agent.note_summary(&call.summary(ctx, ws, &workspace_secrets(ws)?, args)?);
    }
    let answer = call.answer(args);
    // The name of a new collection is not in the arguments, so the registry cannot note the hosts.
    let collections = match &call {
        ImportCall::New(import) => BTreeSet::from([import.collection.clone()]),
        ImportCall::Update(_) => BTreeSet::new(),
    };
    let mut changes = call.into_changes();
    noting_agent_hosts(ws, ctx.caller, ctx.agent.client.as_deref(), &collections, || apply_together(&mut changes, ws))?;
    Ok((answer, changes))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: IMPORT_COLLECTION,
        description: "Import a whole API as a new collection, from `text` or from a `file` in a collection folder: a Postman collection (v2.0/2.1 JSON), OpenAPI 3 or Swagger 2 (JSON or YAML), Insomnia v4 JSON, HAR, a .http file, or one or more cURL commands. The kind is recognised by itself. Nothing that exists is overwritten (a taken name gets a number), all of it is imported or nothing. Credentials written in the text are moved to the vault and appear as `{{name}}`; scripts of the other program are kept as notes for the user and never run. With `update`, a newer OpenAPI or Swagger description brings the collection imported from it earlier up to date: new requests are added, changed ones follow the API where the user has not edited them, those the API no longer has are listed and stay. A Postman environment file is imported as a new environment of the existing collection named in `collection`: every value becomes a secret, the answer lists names only. At most 500 requests and folders and 512 KB per call as text; from a file 2000 and 64 MB, and the answer then lists the first 100 of each kind.",
        parameters: || {
            object_schema(
                json!({
                    "text": {"type": "string", "description": "The content of the file, or the cURL commands. Either this or `file`"},
                    "file": {"type": "string", "description": "Instead of `text`: a file inside a collection folder, relative to the workspace, such as `shop/openapi.json`. No hidden files"},
                    "update": {"type": "string", "description": "Only for OpenAPI and Swagger: the existing collection to bring up to date, instead of making a new one"},
                    "name": {"type": "string", "description": "Name of the new collection, only for text that has none itself (cURL, .http)"},
                    "collection": {"type": "string", "description": "Only for a Postman environment: the existing collection that gets it"}
                }),
                &[],
            )
        },
        label: |args| match args["update"].as_str() {
            Some(collection) => format!("Update {collection} from its API description"),
            None if args["collection"].is_string() => "Import an environment".into(),
            None => "Import a collection".into(),
        },
        run: |ctx, args| Ok(import_collection(ctx, args)?.0),
    }
}
