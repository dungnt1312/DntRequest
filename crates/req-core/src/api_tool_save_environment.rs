//! `save_environment`: an agent makes an environment, copies one without its secrets, gives one another name or makes
//! it the default of its collection. Nothing here renews a yes of the user, reads a secret or loosens who may send: the
//! copy of a production environment is one too. Another name or default is asked about unless the
//! user's setting lets it through; another name for a production environment always.

use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, required_str, shown};
use crate::chat_change::{Change, apply_together};
use crate::collection_environment_store::{CollectionEnvironments, ENVIRONMENT_NOT_FOUND};
use crate::environment_change::{EnvironmentChange, default_of};
use crate::environment_store::{EnvVar, Environment, VariableSource, checked_name};
use crate::environment_use::EnvironmentUse;
use crate::name_match::same_name;
use crate::variable_substitution::is_reserved_name;
use crate::workspace_store::Workspace;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

pub(crate) const SAVE_ENVIRONMENT: &str = "save_environment";

/// What one call does.
pub(crate) struct PlannedEnvironment {
    pub changes: Vec<Change>,
    collection: String,
    name: String,
    created: Option<Environment>,
    renamed_from: Option<String>,
    is_default: bool,
    /// Panels and checks that get the new name.
    follow: Option<String>,
}

/// With everything but the secrets, of which only the names are there, and never with who may send.
fn copied(source: &Environment, name: &str) -> Environment {
    let is_secret = |key: &str| source.variables.iter().any(|v| v.secret && v.key.trim() == key.trim());
    let row = |v: &EnvVar| if is_secret(&v.key) { EnvVar { value: String::new(), secret: true, source: VariableSource::Value, ..v.clone() } } else { v.clone() };
    let variables = source.variables.iter().filter(|v| !is_reserved_name(&v.key)).map(row).collect();
    Environment { name: name.to_string(), variables, production: source.production, ..Default::default() }
}

fn wants_default(args: &Value) -> Result<bool> {
    match &args["default"] {
        Value::Null => Ok(false),
        Value::Bool(true) => Ok(true),
        _ => bail!("\"default\" can only be true: to change the default, name the environment that is to be it"),
    }
}

/// Nothing is written. `copy`: the review copy of the chat, which may have a collection the workspace has not.
pub(crate) fn planned_environment(ctx: &ToolContext, args: &Value, copy: Option<&Workspace>) -> Result<PlannedEnvironment> {
    let (ws, staged) = (&ctx.workspace, &ctx.agent.staged);
    let given = |key: &str| anyhow::Ok(optional_str(args, key)?.map(str::trim).filter(|text| !text.is_empty()));
    let wanted = required_str(args, "collection")?;
    let (collection, is_stored) = match (ws.collection_name(wanted), copy.map(|copy| copy.collection_name(wanted))) {
        (Ok(name), _) => (name, true),
        (Err(_), Some(Ok(name))) => (name, false),
        (Err(error), _) => return Err(error),
    };
    let name = checked_name(required_str(args, "name")?.trim())?;
    let (rename_to, copy_from, default) = (given("rename_to")?, given("copy_from")?, wants_default(args)?);
    let store = if is_stored { Some(CollectionEnvironments::open(ws, &collection)?) } else { None };
    let stored = store.as_ref().map_or(Ok(Vec::new()), CollectionEnvironments::list)?;
    let in_vault = |name: &str| store.as_ref().map_or(Ok(false), |store| anyhow::Ok(store.trusted.current()?.has_environment(name)));
    let names = staged.names(&collection, stored.clone());
    let find = |name: &str| names.iter().find(|known| same_name(known, name)).cloned();
    let default_now = match staged.default_of(&collection) {
        Some(name) => Some(name.to_string()),
        None => default_of(copy.filter(|_| !is_stored).unwrap_or(ws), &collection)?.or_else(|| staged.first_of_none(&collection, &stored)),
    };
    let to_default = |after: &str| Change::Environment(EnvironmentChange::Default { collection: collection.clone(), before: default_now.clone(), after: after.to_string() });

    let Some(found) = find(&name) else {
        ensure!(rename_to.is_none(), "{ENVIRONMENT_NOT_FOUND}: {name}, so it cannot get another name");
        ensure!(!in_vault(&name)?, "the file of an environment {name} is missing, but the app still keeps its secrets; use another name, or ask the user");
        let created = match copy_from {
            Some(source) => {
                let Some(source) = find(source) else { bail!("{ENVIRONMENT_NOT_FOUND}: {source}, the one to copy") };
                let source = if is_stored { staged.load(ws, &collection, &source)? } else { staged.load_only_staged(ws, &collection, &source)? };
                copied(&source, &name)
            }
            None => Environment { name: name.clone(), ..Default::default() },
        };
        let mut changes = vec![Change::NewEnvironment { collection: collection.clone(), environment: created.clone() }];
        // The only one is the default anyway.
        changes.extend((default && !names.is_empty()).then(|| to_default(&name)));
        return Ok(PlannedEnvironment { changes, is_default: default || names.is_empty(), collection, name, created: Some(created), renamed_from: None, follow: None });
    };
    ensure!(copy_from.is_none(), "environment {found} exists already; \"copy_from\" only makes a new one");
    ensure!(rename_to.is_some() || default, "environment {found} exists already, and nothing about it is to change");
    let was_default = default_now.as_deref().is_some_and(|name| same_name(name, &found));
    let mut planned = PlannedEnvironment { changes: Vec::new(), name: found.clone(), created: None, renamed_from: None, is_default: default || was_default, follow: None, collection: collection.clone() };
    if let Some(to) = rename_to {
        let to = checked_name(to)?;
        ensure!(to != found, "the environment is called {to} already");
        ensure!(stored.contains(&found), "environment {found} waits for review; it gets another name after the user applied it");
        ensure!(same_name(&to, &found) || (find(&to).is_none() && !in_vault(&to)?), "environment already exists: {to}");
        planned.follow = EnvironmentUse::of(ws, &collection, &found)?.text();
        planned.changes.push(Change::Environment(EnvironmentChange::Rename { collection: collection.clone(), from: found.clone(), to: to.clone() }));
        (planned.renamed_from, planned.name) = (Some(found.clone()), to);
    }
    ensure!(!(default && was_default) || rename_to.is_some(), "environment {found} is the default already");
    planned.changes.extend((default && !was_default).then(|| to_default(&planned.name)));
    Ok(planned)
}

impl PlannedEnvironment {
    /// For the agent.
    pub fn answer(&self) -> Value {
        let mut out = json!({"saved": true, "collection": self.collection, "environment": self.name, "created": self.created.is_some(), "default": self.is_default});
        if let Some(created) = &self.created {
            let names = |secret: bool| created.variables.iter().filter(|v| v.secret == secret).map(|v| v.key.trim()).collect::<Vec<_>>();
            out["variables"] = json!(names(false));
            out["secrets_without_value"] = json!(names(true));
            out["production"] = json!(created.production);
        }
        if let Some(from) = &self.renamed_from {
            out["renamed_from"] = json!(from);
            out["note"] = json!("What the user confirmed for the old name counts no more: scheduled panels and checks, value panels, captures. It waits for the user again, unless their settings let it through. Tell the user.");
        }
        if let Some(follow) = &self.follow {
            out["also_changed"] = json!(follow);
        }
        out
    }
}

/// Does it, and tells what was changed.
pub(crate) fn save_environment(ctx: &ToolContext, args: &Value) -> Result<(Value, Vec<Change>)> {
    let mut planned = planned_environment(ctx, args, None)?;
    apply_together(&mut planned.changes, &ctx.workspace)?;
    Ok((planned.answer(), planned.changes))
}

fn label(args: &Value) -> String {
    let name = shown(args, "name");
    match (args["rename_to"].as_str(), args["default"] == true) {
        (Some(to), _) => format!("Rename environment {name} to {to}"),
        (None, true) if args["copy_from"].is_null() => format!("Make {name} the default environment"),
        _ => format!("Create environment {name}"),
    }
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: SAVE_ENVIRONMENT,
        description: "Create an environment of a collection, empty or as a copy (`copy_from`), give an existing one another name (`rename_to`), or make one the default. A copy has the visible values and the names of the secrets, whose values are empty for the user to fill in or for set_variables; the copy of a production environment is a production environment. The first environment of a collection becomes its default. Another name, and another default, may ask the user; another name for a production environment always does. Panels and scheduled checks that use a renamed environment follow, and may wait for the user's approval again. Variables are set with set_variables.",
        parameters: || {
            object_schema(
                json!({
                    "collection": {"type": "string", "description": "Collection name (top-level folder)"},
                    "name": {"type": "string", "description": "Environment name; created when there is none of that name"},
                    "rename_to": {"type": "string", "description": "Another name for an existing environment"},
                    "copy_from": {"type": "string", "description": "Only for a new environment: the one to copy"},
                    "default": {"type": "boolean", "description": "true = requests that name no environment use this one from now on"}
                }),
                &["collection", "name"],
            )
        },
        label,
        run: |ctx, args| Ok(save_environment(ctx, args)?.0),
    }
}
