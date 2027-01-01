//! Hook scripts in the tools of agents. An agent reads the scripts and may write one, like any other text of a request or a
//! folder; the file is all it changes. Whether a script may run, and which inherited one a request skips, is the user's to
//! say (`hook_approvals`): nothing here, and nothing these functions call, gives a yes.

use crate::api_tool_registry::ToolContext;
use crate::approvals_inbox_captures::has_store;
use crate::hook_approvals::is_same_script;
use crate::hook_editor_state::{KnownHooks, RunState, RunsRow};
use crate::hook_engine_types::HookLimits;
use crate::item_path::ItemPath;
use crate::agent_written_scripts::note_agent_scripts;
use crate::request_hooks::{HookPlace, HookSlot, Hooks};
use crate::request_model::RequestDoc;
use crate::send_gateway::SendContext;
use crate::send_gateway_commands::commands_of;
use crate::send_target::load_target;
use crate::workspace_store::Workspace;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

const WAITS: &str = "waiting for the user's review: nothing it belongs to is sent before the user has read the script and approved it in the app. No tool can do that. Tell the user.";
const SKIP_IS_FOR_THE_USER: &str = "only the user can skip a hook, in the app; leave \"skipInherited\" out";

/// For the tools that write one.
pub(crate) const SCRIPT_HELP: &str = "JavaScript that runs around every send. A script you write waits for the user when they have chosen so; the result says it. Until they have read and approved it, no request it belongs to is sent, and you cannot approve it. Put no secret into it; read one with vars.get(name). Before the request: request.method, request.url, request.headers.get(name), request.headers.set(name, value), request.headers.remove(name), the same three of request.query, request.body.text()/json()/setText(text). After the answer: also response.status, response.headers.get(name), response.text(), response.json(), response.timeMs, and `return retry()` to send once more. Both: vars.get(name), vars.set(name, value) (kept as a secret; it may need the user's yes), await vars.refresh(name), await send('folder/request', {vars}) for a saved request of the same collection, crypto.sha256/hmacSha256(key, text), console.log, throw to stop. A hook cannot send the request to another server.";

pub(crate) fn hooks_schema() -> Value {
    json!({
        "type": "object",
        "description": SCRIPT_HELP,
        "properties": {
            "before": {"type": "string", "description": "Runs before the request is sent; an empty text removes it. Left out: stays as it is"},
            "after": {"type": "string", "description": "Runs when the answer is there; an empty text removes it. Left out: stays as it is"}
        }
    })
}

/// `base` with the scripts of `patch`. What was imported stays, and is no agent's to write.
pub(crate) fn patched_hooks(base: &Hooks, patch: &Value) -> Result<Hooks> {
    let Some(patch) = patch.as_object() else { bail!("\"hooks\" must be an object with \"before\" and \"after\"") };
    let mut hooks = base.clone();
    for (slot, script) in patch {
        let text = match script {
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            _ => bail!("the script \"{slot}\" of \"hooks\" must be a text"),
        };
        let limit = HookLimits::DEFAULT.script_bytes;
        ensure!(text.len() <= limit, "a script can have at most {} KB", limit >> 10);
        match slot.as_str() {
            "before" => hooks.before = text,
            "after" => hooks.after = text,
            other => bail!("a tool can write only \"before\" and \"after\" of \"hooks\", not \"{other}\""),
        }
    }
    Ok(hooks)
}

pub(crate) fn refuse_skipping(field: &str) -> Result<()> {
    ensure!(!["skipInherited", "skip_inherited"].contains(&field), SKIP_IS_FOR_THE_USER);
    Ok(())
}

/// `hooks`: those of a file, on their way to an agent. A script of another program may hold a password that no mask knows, so
/// an agent learns only that there is one.
pub(crate) fn hide_imported(hooks: &mut Value) {
    let Some(notes) = hooks.get_mut("imported").and_then(Value::as_object_mut) else { return };
    for note in notes.values_mut() {
        let lines = note.as_str().map_or(0, |text| text.lines().count());
        *note = json!(format!("(imported script, {}, not run. Only the user can read it, in the app)", counted(lines, "line")));
    }
}

fn rows_json(rows: Vec<RunsRow>) -> Value {
    let row = |row: RunsRow| {
        let state = match row.state {
            RunState::Approved => "approved",
            RunState::Skipped => "skipped",
            RunState::Waiting | RunState::Typed => "waiting",
        };
        let mut out = json!({"name": row.place.to_string(), "state": state});
        if let Some(folder) = row.from {
            out["from"] = json!(folder.as_str());
        }
        out
    };
    rows.into_iter().map(row).collect()
}

fn counted(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// Commands the request itself needs. A script may ask for more, which only running it would tell.
fn commands(ctx: &ToolContext, definitions: &Workspace, path: &ItemPath, doc: &RequestDoc, environment: Option<&str>) -> usize {
    if !has_store(&ctx.workspace, path.collection()).unwrap_or(false) {
        return 0;
    }
    let context = SendContext { definitions: Some(definitions.clone()), ..SendContext::of_tool(ctx) };
    // The tool that reads a request must not fail for an environment that cannot be read; sending says what is wrong.
    let Ok(mut target) = load_target(&context, Some(path.collection()), Some(path), environment) else { return 0 };
    let doc = target.inherited.apply(doc);
    target.scope_for(None).map_or(0, |scope| commands_of(&doc, &scope).len())
}

/// Adds to the answer about the request at `path` which hooks it has and what a send would start. Nothing is run. The files
/// are those of `definitions` (the chat's review copy, which has no vault); the approvals are the real ones.
pub(crate) fn add_hooks_of_request(out: &mut Value, ctx: &ToolContext, definitions: &Workspace, path: &ItemPath, doc: &RequestDoc, environment: Option<&str>) -> Result<()> {
    if path.parent().is_none() {
        return Ok(());
    }
    let known = KnownHooks::of_request(definitions, path)?.approved_in(&ctx.workspace, path.collection())?;
    let rows = known.runs_here(known.in_file(), known.in_file());
    let hooks = rows.iter().filter(|row| row.state != RunState::Skipped).count();
    let commands = commands(ctx, definitions, path, doc, environment);
    if hooks + commands > 0 {
        let more = if hooks > 0 { " (a hook can start more)" } else { "" };
        let parts: Vec<String> = [(hooks, "hook"), (commands, "command")].into_iter().filter(|(count, _)| *count > 0).map(|(count, what)| counted(count, what)).collect();
        out["would_run"] = json!(format!("{} would run{more}", parts.join(" and ")));
    }
    out["hooks"] = rows_json(rows);
    Ok(())
}

/// The same for a folder or a collection.
pub(crate) fn add_hooks_of_folder(out: &mut Value, ctx: &ToolContext, definitions: &Workspace, folder: &ItemPath) -> Result<()> {
    // One that is not there yet in the workspace itself has no approvals.
    let known = KnownHooks::of_folder(definitions, folder)?.approved_in(&ctx.workspace, folder.collection())?;
    out["hooks"] = rows_json(known.runs_here(known.in_file(), known.in_file()));
    Ok(())
}

/// Notes that an agent wrote `after` over `before` into the file of the request or folder at `path`, and adds to the answer of
/// its tool what this means: nothing when no script is another one, or when it may run as it is.
pub(crate) fn note_written(out: &mut Value, ctx: &ToolContext, path: &ItemPath, is_request: bool, before: &Hooks, after: &Hooks) {
    let slots = [HookSlot::Before, HookSlot::After].into_iter().filter(|slot| !is_same_script(before.script(*slot), after.script(*slot)));
    let written: Vec<_> = slots.map(|slot| (if is_request { HookPlace::request(path, slot) } else { HookPlace::folder(path, slot) }, after.script(slot))).collect();
    if written.is_empty() || (is_request && path.parent().is_none()) {
        return;
    }
    // One that could not be noted waits.
    if let Err(error) = note_agent_scripts(ctx, path.collection(), &written) {
        crate::error_log::note_error("could not note who wrote a hook", error.as_ref());
    }
    let known = if is_request { KnownHooks::of_request(&ctx.workspace, path) } else { KnownHooks::of_folder(&ctx.workspace, path) };
    // When the approvals cannot be read nothing is sent either.
    if known.map_or(true, |known| !known.waiting(known.in_file()).is_empty()) {
        out["hooks_note"] = json!(WAITS);
    }
}
