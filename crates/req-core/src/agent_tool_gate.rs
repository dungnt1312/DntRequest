//! The one way an agent's tool call runs, for the MCP server and the chat alike: a locked agent is
//! turned away (but for tools that only read), arguments holding a secret's value are refused (but for a value that is stored as a
//! secret, which may be one already), and everything that comes back (results and errors, of any
//! tool, also one added later) has every secret of the workspace replaced by `{{name}}`. When the
//! secrets cannot be read, nothing runs.

use crate::agent_written_addresses::{can_be_listed, collections_in};
use crate::agent_environment_choice::environment_of_call;
use crate::api_tool_environments::{known_environment, stores_secret};
use crate::api_tool_import_collection::{IMPORT_COLLECTION, ImportCall};
use crate::api_tool_registry::{ToolContext, default_registry};
use crate::api_tool_monitor::{QUERY_LOG, ROW_ID};
use crate::api_tool_response_body::READ_RESPONSE_BODY;
use crate::api_tool_save_example::SAVE_EXAMPLE;
use crate::chat_outbound_redaction::{collection_of_secret, secrets_by_collection, workspace_secrets};
use crate::curl_command::parse_curl;
use crate::import_source::with_text_of_file;
use crate::mcp_tool_permissions::ToolGroup;
use crate::postman_environment_plan::{note_known_values, without_stored_values};
use crate::secret_argument_place::argument_place;
use crate::secret_guess_guard::{HitSecret, left_text, locked_text, note_hit, note_stored, refusal, turns_away};
use crate::secret_mask::SecretSet;
use crate::variable_edit::{SET_VARIABLE, SET_VARIABLES};
use anyhow::{Result, anyhow, bail, ensure};
use serde_json::Value;

pub(crate) const UNREADABLE: &str = "the secrets of the workspace could not be read, so the tools are off; the user has to look at it in the app";

fn mask_value(value: &mut Value, secrets: &SecretSet) {
    match value {
        Value::String(text) => *text = secrets.mask(text),
        Value::Array(items) => items.iter_mut().for_each(|v| mask_value(v, secrets)),
        Value::Object(map) => map.values_mut().for_each(|v| mask_value(v, secrets)),
        _ => {}
    }
}

fn find_in(value: &Value, secrets: &SecretSet) -> Option<String> {
    match value {
        Value::String(text) => secrets.find_guess(text).map(String::from),
        // A PIN may come as a number.
        Value::Number(number) => secrets.find_guess(&number.to_string()).map(String::from),
        Value::Array(items) => items.iter().find_map(|v| find_in(v, secrets)),
        Value::Object(map) => map.iter().find_map(|(key, v)| secrets.find_guess(key).map(String::from).or_else(|| find_in(v, secrets))),
        _ => None,
    }
}

/// A shell command can spell a value in ways only its parser undoes.
fn find_in_curl(args: &Value, secrets: &SecretSet) -> Option<String> {
    let doc = parse_curl(args["curl"].as_str()?).ok()?;
    find_in(&serde_json::to_value(doc).ok()?, secrets)
}

fn find_in_arguments(args: &Value, secrets: &SecretSet) -> Option<String> {
    find_in(args, secrets).or_else(|| find_in_curl(args, secrets))
}

/// What a call is checked for.
struct Checked<'a> {
    /// Its tool changes and sends nothing.
    reads: bool,
    args: &'a Value,
    /// Values that are not in `args` because the call stores them as secrets, and the argument they stood in. Being one
    /// already is no reason to refuse them: the agent gets the answer any value gets, and the user hears of the match.
    stored: Vec<String>,
    stored_in: &'static str,
    /// Names the argument a secret was found in.
    place: &'a dyn Fn(&SecretSet) -> Option<String>,
}

/// Refuses a call whose arguments hold a secret's value: for the tools of external servers, whose answers may repeat
/// what they were given.
pub fn check_arguments(ctx: &ToolContext, args: &Value) -> Result<SecretSet> {
    check(ctx, Checked { reads: false, args, stored: Vec::new(), stored_in: "", place: &|_| None }).map(|(secrets, _)| secrets)
}

/// Returns the secrets, and what the agent has to be told about values it stores.
fn check(ctx: &ToolContext, call: Checked) -> Result<(SecretSet, Option<String>)> {
    let (ws, caller, args) = (&ctx.workspace, ctx.caller, call.args);
    if turns_away(ws, caller, call.reads) {
        bail!(locked_text(call.reads));
    }
    let secrets = workspace_secrets(ws).map_err(|_| anyhow!(UNREADABLE))?;
    let in_stored = |secrets: &SecretSet| call.stored.iter().find_map(|value| secrets.find_stored(value).err());
    let find = |secrets: &SecretSet| find_in_arguments(args, secrets).or_else(|| in_stored(secrets));
    if let Some(name) = find(&secrets) {
        let collection = collection_of_secret(ws, &name, find);
        let place = (call.place)(&secrets).or_else(|| in_stored(&secrets).map(|_| call.stored_in.to_string()));
        bail!(refusal(note_hit(ws, caller, HitSecret::of(&secrets, &name, collection.as_deref())), place.as_deref()));
    }
    if call.stored.is_empty() {
        return Ok((secrets, None));
    }
    // Also when all values are new: the agent must not see from the time which ones are known.
    let collections = secrets_by_collection(ws);
    let mut counted = Vec::new();
    for value in &call.stored {
        let Some((name, short)) = secrets.find_stored(value).ok().flatten() else { continue };
        let own = |set: &SecretSet| set.find_stored(value).ok().flatten().is_some_and(|(found, _)| found == name);
        let collection = collections.iter().find(|(_, set)| own(set)).map(|(collection, _)| collection.as_str());
        ctx.agent.note_known_value(&name, collection);
        counted.extend(note_stored(ws, caller, HitSecret::of(&secrets, &name, collection), value, short));
    }
    let what = match counted.len() {
        1 => "A value this call stores is".to_string(),
        n => format!("{n} values this call stores are"),
    };
    let note = counted.last().map(|left| format!("{what} short and a secret of the user already. That is allowed, but it can be a way to guess, so it counted like a refused call. {}", left_text(*left)));
    Ok((secrets, note))
}

/// A call that stores secrets, with the arguments to run it with. They say so themselves: by the time they count (a
/// change waits for review) the variable could have become a visible one, and the value was checked as a secret.
struct Storing {
    args: Value,
    /// `args` without the values.
    rest: Value,
    values: Vec<String>,
    values_in: &'static str,
}

impl Storing {
    fn of(ctx: &ToolContext, name: &str, args: &Value) -> Option<Self> {
        let several = name == SET_VARIABLES;
        if !several && name != SET_VARIABLE {
            return None;
        }
        let environment = args["collection"].as_str().and_then(|collection| {
            let named = if several { environment_of_call(ctx, collection, args["environment"].as_str()).ok()? } else { args["environment"].as_str().map(String::from) };
            known_environment(&ctx.workspace, collection, &named?)
        });
        let mut storing = Self { args: args.clone(), rest: Value::Null, values: Vec::new(), values_in: if several { "/variables" } else { "/value" } };
        let is_stored = |item: &Value| item["value"].is_string() && stores_secret(item, environment.as_ref());
        let mut places = Vec::new();
        if several {
            for (at, item) in storing.args["variables"].as_array_mut().into_iter().flatten().enumerate().filter(|(_, item)| is_stored(item)) {
                item["secret"] = Value::Bool(true);
                places.push(format!("/variables/{at}/value"));
            }
        } else if is_stored(args) {
            storing.args["secret"] = Value::Bool(true);
            places.push("/value".to_string());
        }
        storing.rest = storing.args.clone();
        for place in &places {
            let value = storing.rest.pointer_mut(place).map(Value::take);
            storing.values.extend(value.and_then(|value| value.as_str().map(String::from)));
        }
        (!places.is_empty()).then_some(storing)
    }
}

/// What of `args` is searched for secrets. Where a page starts and which row of the log is meant are numbers the app gave
/// out itself, and a PIN may be a part of them; neither the answer nor an error says more about such a number than about
/// any other.
fn searched(name: &str, args: &Value) -> Value {
    let given_out: &[&str] = match name {
        READ_RESPONSE_BODY => &["offset", "limit"],
        QUERY_LOG => &[ROW_ID, "offset"],
        SAVE_EXAMPLE => &["from_log"],
        _ => &[],
    };
    let mut searched = args.clone();
    if let Some(map) = searched.as_object_mut() {
        map.retain(|key, value| !(given_out.contains(&key.as_str()) && value.is_u64()));
    }
    searched
}

/// `name`: one of the app's own tools. `run` gets the arguments to use.
pub(crate) fn run_gated(ctx: &ToolContext, name: &str, args: &Value, run: impl FnOnce(&Value) -> Result<Value>) -> Result<Value> {
    if name == IMPORT_COLLECTION && !args["file"].is_null() {
        // First the call as it is: a locked agent, or one with a guess in the path, learns nothing about files.
        let secrets = check_arguments(ctx, args)?;
        let whole = with_text_of_file(ctx, args).map_err(|error| anyhow!(secrets.mask(&format!("{error:#}"))))?;
        return run_checked(ctx, name, whole.as_ref().unwrap_or(args), run);
    }
    run_checked(ctx, name, args, run)
}

fn run_checked(ctx: &ToolContext, name: &str, args: &Value, run: impl FnOnce(&Value) -> Result<Value>) -> Result<Value> {
    // Where the agent wrote what an import reads.
    let source = if args["file"].is_string() { "/file" } else { "/text" };
    let storing = Storing::of(ctx, name, args);
    // The values of a Postman environment are no guesses (`postman_environment_plan`); all else in its text is checked.
    let (without_imported, imported) = without_stored_values(name, args).unzip();
    let (args, rest, stored, stored_in) = match storing {
        Some(storing) => (&storing.args.clone(), storing.rest, storing.values, storing.values_in),
        None => (args, without_imported.unwrap_or_else(|| searched(name, args)), Vec::new(), ""),
    };
    let place = |secrets: &SecretSet| {
        let schema = default_registry().get(name)?.parameters();
        let found = argument_place(&rest, &schema, |value| find_in(value, secrets).is_some());
        let found = found.map(|place| if place == "/text" { source.to_string() } else { place });
        found.or_else(|| find_in_curl(&rest, secrets).map(|_| "/curl".to_string()))
    };
    let reads = ToolGroup::of(name) == ToolGroup::Read;
    let (before, note) = check(ctx, Checked { reads, args: &rest, stored, stored_in, place: &place })?;
    if let Some(values) = imported {
        note_known_values(&ctx.workspace, &ctx.agent, &values);
    }
    if name == IMPORT_COLLECTION && let Ok(import) = ImportCall::plan(ctx, args) {
        check(ctx, Checked { reads, args: &import.written(), stored: Vec::new(), stored_in: "", place: &|_| Some(source.to_string()) })?;
    }
    // Else a host the agent writes there could not be told from one that was there before.
    ensure!(can_be_listed(&ctx.workspace, &collections_in(args)), UNREADABLE);
    let result = run(args);
    // Read again: the tool may have stored a new secret. The old values still count.
    let after = workspace_secrets(&ctx.workspace).map_err(|_| anyhow!(UNREADABLE))?;
    let mask = |text: &str| after.mask(&before.mask(text));
    match result {
        Ok(mut value) => {
            mask_value(&mut value, &before);
            mask_value(&mut value, &after);
            if let (Some(note), Some(fields)) = (note, value.as_object_mut()) {
                fields.insert("secret_note".to_string(), note.into());
            }
            Ok(value)
        }
        Err(error) => Err(anyhow!("{}{}", mask(&format!("{error:#}")), note.map(|note| format!(" ({note})")).unwrap_or_default())),
    }
}
