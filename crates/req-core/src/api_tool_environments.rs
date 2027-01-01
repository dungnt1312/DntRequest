//! Tools over a collection's environments: list, read (secrets by name only) and set one
//! variable or several. Nothing here can reveal a secret, make one visible or change who may send.

use crate::agent_approval_defaults::{ApprovalPlace, defaults_of};
use crate::agent_call_trail::{not_allowed, refusal_text};
use crate::approvals_let_through::{AllowedAction, note_allowed_action};
use crate::agent_environment_choice::{PanelEnvironment, environment_of_call};
use crate::agent_variable_write::write_variables;
use crate::api_tool_registry::{FnTool, ToolContext, object_schema, optional_str, required_str, shown};
use crate::caller_policy::{Access, Caller};
use crate::captured_values::mask_kept;
use crate::chat_change_capture::environment_of;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::CollectionSettings;
use crate::collection_variable_write::apply_checked;
use crate::environment_store::{Environment, VariableSource};
use crate::mcp_action_question::changed_since;
use crate::name_match::same_name;
use crate::project_ref::{ProjectKey, ProjectRef};
use crate::question_fingerprint::fingerprint;
use crate::secret_mask::SecretSet;
use crate::send_gateway::{ConfirmSend, QuestionPurpose, SendQuestion};
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_edit::{MAX_VARIABLES_PER_CALL, SET_VARIABLE, SET_VARIABLES, SetCall, VariableEdit};
use crate::workspace_store::Workspace;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::sync::Arc;

const COLLECTION_HELP: &str = "Collection name (top-level folder)";

fn list_environments(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let collection = required_str(args, "collection")?;
    let store = CollectionEnvironments::open(&ctx.workspace, collection)?;
    let active = match ctx.environments.get(collection) {
        Some(PanelEnvironment::Chosen(name)) => store.find(name)?,
        _ => None,
    };
    let default = CollectionSettings::load_or_create(&ctx.workspace, collection)?.default_environment;
    let stored = store.list()?;
    let default = default.or_else(|| ctx.agent.staged.first_of_none(collection, &stored));
    let names = ctx.agent.staged.names(collection, stored);
    // What is asked about here is only read; the user alone changes it.
    let may_send: serde_json::Map<String, Value> = names.iter().map(|name| anyhow::Ok((name.clone(), json!(may_send(ctx, &store, collection, name)?)))).collect::<Result<_>>()?;
    Ok(json!({"collection": collection, "environments": names, "default": default, "active": active, "may_send": may_send, "allowed_hosts": store.trusted.allowed_hosts()}))
}

/// What the user lets the calling kind of agent do with the environment.
fn may_send(ctx: &ToolContext, store: &CollectionEnvironments, collection: &str, name: &str) -> Result<Access> {
    let (production, policy) = match store.find(name)? {
        Some(found) => store.trusted.environment_policy(&found),
        // Staged: as it will be.
        None => ctx.agent.staged.load(&ctx.workspace, collection, name).map(|staged| (staged.production, staged.policy))?,
    };
    Ok(policy.access(ctx.caller, production))
}

fn read_environment(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let collection = required_str(args, "collection")?;
    let name = environment_of_call(ctx, collection, optional_str(args, "environment")?)?;
    let name = name.ok_or_else(|| anyhow!("no environment selected: pass the \"environment\" argument"))?;
    let store = CollectionEnvironments::open(&ctx.workspace, collection)?;
    let environment = ctx.agent.staged.load(&ctx.workspace, collection, &name)?;
    let commands = store.commands_set(&name)?;
    // A secret pasted into a visible variable is still not shown.
    let mut mask = SecretSet::of(&environment);
    TrustedCollection::open(&ctx.workspace, collection)?.add_all_secrets(&mut mask);
    ctx.agent.staged.add_secrets(&mut mask);
    mask_kept(&ctx.workspace, &mut mask);
    let variables: Vec<Value> = environment
        .variables
        .iter()
        .map(|v| {
            let mut row = json!({"key": v.key, "secret": v.secret, "enabled": v.enabled});
            if v.source == VariableSource::Command {
                row["source"] = json!("command");
                row["set_on_this_computer"] = json!(commands.contains(v.key.trim()));
            }
            if !v.secret {
                row["value"] = json!(mask.mask(&v.value));
            }
            row
        })
        .collect();
    Ok(json!({"collection": collection, "environment": environment.name, "production": environment.production, "variables": variables}))
}

/// A secret an agent gave another value without a question.
pub(crate) fn replaced_by_setting(collection: &str, environment: &str, name: &str, (caller, client): (Caller, Option<String>), in_call: bool) -> AllowedAction {
    AllowedAction {
        collection: collection.to_string(),
        place: ApprovalPlace::secret(environment, name),
        what: format!("New value of the secret {name}"),
        shown_place: crate::approvals_inbox::place_of(collection, Some(environment)),
        why: "The value before is gone from the environment.".to_string(),
        caller,
        client,
        in_call,
    }
}

/// Whether the user is asked about the edit by the kind "Replace a secret": a secret gets another value, goes or is
/// switched off, or something the user had switched off takes part again or goes.
fn is_for_the_user(edit: &VariableEdit, before: Option<&Environment>) -> bool {
    before.is_some_and(|env| edit.replaces_secret(&env.variables) || edit.touches_switched_off(&env.variables))
}

/// Whether the setting "Agent approvals" answers for each edit of `call` that is for the user.
pub(crate) fn edits_let_through(ws: &Workspace, call: &SetCall) -> Result<bool> {
    let before = known_environment(ws, &call.collection, &call.environment);
    let mut asked = call.edits.iter().filter(|edit| is_for_the_user(edit, before.as_ref())).peekable();
    if asked.peek().is_none() {
        return Ok(true);
    }
    let defaults = defaults_of(ws, &call.collection)?;
    Ok(asked.all(|edit| defaults.let_through(&ApprovalPlace::secret(&call.environment, &edit.key))))
}

/// What was done without a question, for the rows "Allowed by setting".
fn note_done_by_setting(ctx: &ToolContext, call: &SetCall, before: Option<&Environment>) {
    for edit in call.edits.iter().filter(|edit| is_for_the_user(edit, before)) {
        let key = &edit.key;
        let was_secret = before.is_some_and(|env| env.variables.iter().any(|v| v.secret && edit.is_of(v)));
        let was_off = before.is_some_and(|env| edit.touches_switched_off(&env.variables));
        let row = replaced_by_setting(&call.collection, &call.environment, key, (ctx.caller, ctx.agent.client.clone()), true);
        let row = match () {
            _ if edit.remove && was_secret => AllowedAction { what: format!("Secret {key} removed"), why: "Its value is gone from the environment.".into(), ..row },
            _ if edit.remove => AllowedAction { what: format!("Variable {key} removed"), why: "You had switched it off.".into(), ..row },
            _ if was_off => AllowedAction { what: format!("Variable {key} switched on"), why: "You had switched it off; requests use it again.".into(), ..row },
            _ if edit.value.is_none() && edit.enabled == Some(false) => AllowedAction { what: format!("Secret {key} switched off"), why: "Requests go out without it.".into(), ..row },
            _ => row,
        };
        ctx.agent.note_by_setting();
        note_allowed_action(&ctx.workspace, row);
    }
}

/// Asks about the secrets that get another value, then writes all of `call` or nothing.
fn set(ctx: &ToolContext, call: &SetCall) -> Result<(Option<Environment>, Environment, bool)> {
    let SetCall { collection, environment, edits } = call;
    let store = CollectionEnvironments::open(&ctx.workspace, collection)?;
    // What the user was asked about already in this call is theirs.
    let by_setting = ctx.agent.answer().is_none() && edits_let_through(&ctx.workspace, call)?;
    if let Some(replaced) = replaced_secrets(ctx, call)?.filter(|_| !by_setting) {
        confirm_replacement(ctx, &replaced)?;
    }
    let before = known_environment(&ctx.workspace, collection, environment);
    let (name, created) = write_variables(&ctx.workspace, collection, environment, edits, before.as_ref())?;
    if by_setting {
        note_done_by_setting(ctx, call, before.as_ref());
    }
    Ok((before, store.load(&name)?, created))
}

fn set_environment_variable(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let call = SetCall::of(ctx, SET_VARIABLE, args)?;
    let (_, now, created) = set(ctx, &call)?;
    let enabled = now.variables.iter().any(|v| v.enabled && call.edits.iter().any(|edit| edit.is_of(v)));
    let mut out = json!({"saved": true, "collection": call.collection, "environment": now.name, "key": call.edits[0].key, "created_environment": created, "enabled": enabled});
    if !enabled {
        out["note"] = json!("the user switched this variable off; set_variables with `\"enabled\": true` switches it on again, which may ask the user");
    }
    Ok(out)
}

fn set_variables(ctx: &ToolContext, args: &Value) -> Result<Value> {
    let call = SetCall::of(ctx, SET_VARIABLES, args)?;
    // Nobody is asked about a call that is not possible.
    ensure_possible(known_environment(&ctx.workspace, &call.collection, &call.environment).as_ref(), &call.edits)?;
    let (before, now, created) = set(ctx, &call)?;
    let is_new = |edit: &VariableEdit| before.as_ref().is_none_or(|env| !env.variables.iter().any(|v| edit.is_of(v)));
    let set_row = |edit: &VariableEdit| now.variables.iter().find(|v| edit.is_of(v)).map(|v| json!({"key": edit.key, "secret": v.secret, "enabled": v.enabled, "created": is_new(edit)}));
    let row = |edit: &VariableEdit| if edit.remove { Some(json!({"key": edit.key, "removed": true})) } else { set_row(edit) };
    let rows: Vec<Value> = call.edits.iter().filter_map(row).collect();
    Ok(json!({"saved": true, "collection": call.collection, "environment": now.name, "created_environment": created, "variables": rows}))
}

/// Fails, and names the variable, when one of `edits` is not possible.
pub(crate) fn ensure_possible(before: Option<&Environment>, edits: &[VariableEdit]) -> Result<()> {
    let mut variables = before.map(|env| env.variables.clone()).unwrap_or_default();
    edits.iter().try_for_each(|edit| apply_checked(&mut variables, edit))
}

pub(crate) fn known_environment(ws: &Workspace, collection: &str, environment: &str) -> Option<Environment> {
    environment_of(ws, collection, environment).or_else(|| CollectionEnvironments::open(ws, collection).ok()?.remembered(environment).ok()?)
}

/// Whether `item`, a call of `set_environment_variable` or one entry of `set_variables`, stores its value as a secret
/// of `environment` (`None` = not known), unless the tool refuses it.
pub(crate) fn stores_secret(item: &Value, environment: Option<&Environment>) -> bool {
    match &item["secret"] {
        Value::Bool(secret) => *secret,
        Value::Null => {
            let Some(key) = item["key"].as_str() else { return false };
            let mut rows = environment.into_iter().flat_map(|env| &env.variables).filter(|v| v.key.trim() == key.trim()).peekable();
            rows.peek().is_none() || rows.any(|v| v.secret)
        }
        _ => false,
    }
}

/// Secrets that get another value: a yes to them is none to those of the same name anywhere else, nor to one more.
pub(crate) struct ReplacedSecrets {
    project: ProjectKey,
    collection: String,
    environment: String,
    names: Vec<String>,
}

impl ReplacedSecrets {
    fn purpose(&self) -> QuestionPurpose {
        match &self.names[..] {
            [name] => QuestionPurpose::ReplaceSecret { name: name.clone() },
            names => QuestionPurpose::ReplaceSecrets { names: names.to_vec() },
        }
    }

    fn is_what_is_asked(&self, question: &SendQuestion) -> bool {
        let same = |mine: &str, asked: &Option<String>| asked.as_deref().is_some_and(|asked| same_name(mine, asked));
        question.purpose == self.purpose() && question.project.key() == self.project && same(&self.collection, &question.collection) && same(&self.environment, &question.environment)
    }
}

/// The variables a call gives another value while they are secrets or become them.
pub(crate) fn replaced_secrets(ctx: &ToolContext, call: &SetCall) -> Result<Option<ReplacedSecrets>> {
    let store = CollectionEnvironments::open(&ctx.workspace, &call.collection)?;
    let known = store.known_variables(&call.environment)?;
    let mut names = Vec::new();
    for edit in call.edits.iter().filter(|edit| edit.replaces_secret(&known)) {
        // Both refused by the store: only the user makes a secret visible, or changes one that comes from a command.
        if edit.secret != Some(false) && !store.is_from_command(&call.environment, &edit.key)? {
            names.push(edit.key.clone());
        }
    }
    let replaced = || ReplacedSecrets { project: ProjectKey::of(&ctx.workspace), collection: call.collection.clone(), environment: call.environment.clone(), names: names.clone() };
    Ok((!names.is_empty()).then(replaced))
}

/// Another value for a secret would send the user's next requests to somebody else's account.
fn confirm_replacement(ctx: &ToolContext, replaced: &ReplacedSecrets) -> Result<()> {
    let ReplacedSecrets { collection, environment, names, .. } = replaced;
    let now = || known_environment(&ctx.workspace, collection, environment).map(|env| env.variables.into_iter().filter(|v| names.iter().any(|name| v.key.trim() == name)).collect::<Vec<_>>());
    let shown = now();
    let question = SendQuestion {
        caller: ctx.caller,
        client: ctx.agent.client.clone(),
        project: ProjectRef::of(&ctx.workspace),
        method: String::new(),
        url: String::new(),
        collection: Some(collection.clone()),
        environment: Some(environment.clone()),
        environment_remark: ctx.environments.remark(Some(collection), Some(environment)),
        item_path: None,
        details: Default::default(),
        purpose: replaced.purpose(),
        fingerprint: fingerprint(&[format!("{shown:?}").as_bytes()]),
    };
    let what = match &names[..] {
        [name] => format!("the secret variable \"{name}\" gets another value"),
        names => format!("the secret variables {} get other values", names.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ")),
    };
    if let Some(why) = not_allowed(|| (ctx.confirm_send)(&question)) {
        bail!(refusal_text(&format!("the user did not confirm that {what}"), why, ctx.caller));
    }
    // The yes was not about a value that came later.
    if now() != shown {
        return Err(changed_since(&format!("Replace the secret {}", names.join(", "))));
    }
    Ok(())
}

/// For a call the user has said yes to after reading that `secrets` are replaced: the tool's own question about
/// exactly that is answered, any other is asked as usual.
pub(crate) fn with_confirmed_replacement(ctx: &ToolContext, secrets: ReplacedSecrets) -> ToolContext {
    let ask = ctx.confirm_send.clone();
    let confirm_send: ConfirmSend = Arc::new(move |question| secrets.is_what_is_asked(question) || ask(question));
    ToolContext { confirm_send, ..ctx.clone() }
}

pub(crate) fn tools() -> Vec<FnTool> {
    vec![
        FnTool {
            name: "list_environments",
            description: "List the environments (sets of `{{var}}` values) of a collection, its default one and the one selected in the app (`active`). `may_send` says per environment what the user lets you do there: `allow`, `ask` (the user is asked before each send) or `deny`. It also lists the hosts that secrets of the collection may go to. Only the user can change either.",
            parameters: || object_schema(json!({"collection": {"type": "string", "description": COLLECTION_HELP}}), &["collection"]),
            label: |args| format!("List environments of {}", shown(args, "collection")),
            run: list_environments,
        },
        FnTool {
            name: "read_environment",
            description: "Read the variables of a collection's environment: names and flags, values only for variables that are not secret. `source: \"command\"` marks a secret whose value comes from a command on the user's computer; use it as {{name}} like any other. Which command that is, is not shown, and only the user can set it.",
            parameters: || {
                object_schema(
                    json!({
                        "collection": {"type": "string", "description": COLLECTION_HELP},
                        "environment": {"type": "string", "description": "Name; default is the one selected in the app, else the collection's default"}
                    }),
                    &["collection"],
                )
            },
            label: |args| format!("Read environment {}", args["environment"].as_str().unwrap_or("in use")),
            run: read_environment,
        },
        FnTool {
            name: SET_VARIABLE,
            description: "Add or change one variable of a collection's environment (the environment is created when missing; for several variables use set_variables). New variables are secret unless `secret` is false; a secret variable stays secret and needs at least 4 characters. The same secret can be stored in several environments. Replacing a secret may ask the user. A variable the user switched off stays off. The value is not echoed back.",
            parameters: || {
                object_schema(
                    json!({
                        "collection": {"type": "string", "description": COLLECTION_HELP},
                        "environment": {"type": "string", "description": "Environment name"},
                        "key": {"type": "string", "description": "Variable name, used as {{key}}"},
                        "value": {"type": "string"},
                        "secret": {"type": "boolean", "description": "Hide the value from agents and logs; omit to keep the current setting"}
                    }),
                    &["collection", "environment", "key", "value"],
                )
            },
            label: |args| format!("Set variable {} in {}", shown(args, "key"), shown(args, "environment")),
            run: set_environment_variable,
        },
        FnTool {
            name: SET_VARIABLES,
            description: "Add, change or remove several variables of one environment in one call, each by the rules of set_environment_variable. All of them are written or, when one is not possible or the user says no, none; the user is asked at most once, about the whole list. New variables are secret unless `secret` is false. Leave out `value` to create an empty variable for the user to fill in, or to keep the value. `enabled` false creates a variable switched off or switches it off; `enabled` true switches one on again that the user had switched off, which may ask the user, and without it such a variable cannot be changed. `remove` true deletes the variable; the user may be asked when it is a secret or was switched off. One that gets its value from a command can only be changed by the user. At most 100. Values are not echoed back.",
            parameters: || {
                let item = object_schema(
                    json!({
                        "key": {"type": "string", "description": "Variable name, used as {{key}}"},
                        "value": {"type": "string"},
                        "secret": {"type": "boolean", "description": "Hide the value from agents and logs; omit to keep the current setting"},
                        "enabled": {"type": "boolean", "description": "Default true"},
                        "remove": {"type": "boolean", "description": "Delete the variable. Stands alone, without `value`, `secret` or `enabled`"}
                    }),
                    &["key"],
                );
                object_schema(
                    json!({
                        "collection": {"type": "string", "description": COLLECTION_HELP},
                        "environment": {"type": "string", "description": "Name, created when missing; default is the one selected in the app, else the collection's default"},
                        "variables": {"type": "array", "items": item, "minItems": 1, "maxItems": MAX_VARIABLES_PER_CALL}
                    }),
                    &["collection", "variables"],
                )
            },
            label: |args| format!("Set {} variables in {}", args["variables"].as_array().map_or(0, Vec::len), args["environment"].as_str().unwrap_or("the environment in use")),
            run: set_variables,
        },
    ]
}
