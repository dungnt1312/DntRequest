//! The app's own MCP server: answers JSON-RPC messages with the tools of the registry, after the
//! owner's permission groups. The HTTP listener and its security checks are in `mcp_server_http`.

use crate::action_summary::SummaryPlace;
use crate::action_summary_changes::summary_of_changes;
use crate::agent_call_trail::not_allowed;
use crate::agent_call_recorder::{UndoPlace, record_without_project, recorded};
use crate::agent_tool_gate::run_gated;
use crate::api_tool_environments::{ReplacedSecrets, with_confirmed_replacement};
use crate::api_tool_registry::{ToolContext, default_registry};
use crate::app_paths::now_ms;
use crate::caller_policy::Access;
use crate::chat_change_capture::{is_write_tool, run_captured};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::chat_write_session::SharedJournal;
use crate::mcp_action_question::{ActionQuestion, ConfirmAction, MovedBySetting};
use crate::mcp_call_log::{CallOutcome, McpCallLog, ToolCall};
use crate::mcp_call_target::{context_of_call, take_project, with_project_argument};
use crate::mcp_jsonrpc::{INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PROTOCOL_VERSION, error_response, response};
use crate::mcp_session_allow::SessionAllows;
use crate::mcp_tool_permissions::{McpPermissions, PERMISSION_DENIED, ToolGroup};
use crate::project_ref::ProjectKey;
use crate::request_log_store::RequestLog;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

pub use crate::mcp_server_http::{ContextFactory, McpServerHandle, McpServerOptions, start_mcp_server};

/// Older revisions a client may ask for; the messages used here are the same in all of them.
const SUPPORTED_VERSIONS: [&str; 3] = [PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];

/// Writes and deletes of MCP agents run one after the other.
static CHANGING: Mutex<()> = Mutex::new(());

/// What is checked before a tool runs, and where calls are noted.
pub struct ToolGate {
    pub permissions: McpPermissions,
    pub confirm: ConfirmAction,
    /// What the user has allowed until the app closes.
    pub session_allows: SessionAllows,
    pub calls: Arc<McpCallLog>,
    /// Where changes can be taken back by the user.
    pub journal: SharedJournal,
    /// For the calls that name no open project.
    pub log: Option<Arc<RequestLog>>,
}

#[derive(Default)]
struct Passed {
    _changing: Option<MutexGuard<'static, ()>>,
    /// The secrets the user has allowed to get another value.
    replaces: Option<ReplacedSecrets>,
    /// Requests go elsewhere without a question.
    moved: Option<MovedBySetting>,
}

impl ToolGate {
    /// Lets the call through or says why not. Blocks while the owner is asked; a yes counts only while what
    /// was shown is still so. The guard, held until the tool is done, keeps other agents from changing it in
    /// between.
    fn pass(&self, ctx: &ToolContext, name: &str, arguments: &Value) -> Result<Passed> {
        let group = ToolGroup::of(name);
        let one_at_a_time = || matches!(group, ToolGroup::Write | ToolGroup::Delete).then(|| CHANGING.lock().unwrap_or_else(PoisonError::into_inner));
        let access = match self.permissions.access(group) {
            _ if ToolGroup::listed(name).is_none() => Access::Deny,
            Access::Ask if self.session_allows.covers(&ProjectKey::of(&ctx.workspace), group) => Access::Allow,
            access => access,
        };
        match access {
            Access::Allow => {
                let guard = one_at_a_time();
                // Replacing a secret is asked about all the same, by the tool itself.
                let Some(question) = ActionQuestion::of_moved_requests(ctx, name, arguments)? else { return Ok(Passed { _changing: guard, ..Default::default() }) };
                if let Some(moved) = question.allowed_by_setting(ctx, name, arguments)? {
                    ctx.agent.note_summary(&question.summary);
                    return Ok(Passed { _changing: guard, moved: Some(moved), ..Default::default() });
                }
                drop(guard);
                self.ask(ctx, question, name, arguments, one_at_a_time)
            }
            Access::Deny => bail!("{} {PERMISSION_DENIED} in DntRequest. Do not retry.", group.label()),
            Access::Ask => self.ask(ctx, ActionQuestion::of_call(ctx, name, arguments)?.with_session_choice(ctx, name, arguments, group)?, name, arguments, one_at_a_time),
        }
    }

    fn ask(&self, ctx: &ToolContext, question: ActionQuestion, name: &str, arguments: &Value, lock: impl Fn() -> Option<MutexGuard<'static, ()>>) -> Result<Passed> {
        ctx.agent.note_summary(&question.summary);
        if let Some(why) = not_allowed(|| ctx.agent.watch(|| (self.confirm)(&question))) {
            bail!("{why}.");
        }
        let guard = lock();
        question.ensure_unchanged(ctx, name, arguments)?;
        Ok(Passed { _changing: guard, replaces: question.replaced_secrets(ctx, name, arguments)?, ..Default::default() })
    }
}

/// Makes the context of one call, for the project it names (`mcp_call_target`). An error is the answer to the agent.
pub type ContextOf<'a> = &'a dyn Fn(Option<&str>) -> Result<ToolContext>;

/// `None` for notifications and responses, which get no answer. No permission groups: the caller
/// of this function is trusted; the HTTP server uses `handle_gated_message`.
pub fn handle_mcp_message(msg: &Value, ctx: &ToolContext) -> Option<Value> {
    dispatch(msg, &|_| Ok(ctx.clone()), None)
}

/// `context` is asked once per tool call (twice for `list_projects` without a project) and for nothing else: the question to the user and the tool share what it
/// gives.
pub fn handle_gated_message(msg: &Value, context: ContextOf, gate: &ToolGate) -> Option<Value> {
    dispatch(msg, context, Some(gate))
}

fn dispatch(msg: &Value, context: ContextOf, gate: Option<&ToolGate>) -> Option<Value> {
    let Some(method) = msg["method"].as_str() else {
        let is_response = msg.get("result").is_some() || msg.get("error").is_some();
        return (!is_response).then(|| error_response(&msg["id"], INVALID_REQUEST, "invalid request"));
    };
    let id = msg.get("id")?;
    let params = &msg["params"];
    Some(match method {
        "initialize" => response(id, initialize(params)),
        "ping" => response(id, json!({})),
        "tools/list" => response(id, tool_list()),
        "tools/call" => match params["name"].as_str().filter(|name| default_registry().get(name).is_some()) {
            Some(name) => response(id, call_tool(context, gate, name, &params["arguments"])),
            None => error_response(id, INVALID_PARAMS, &format!("unknown tool: {}", params["name"])),
        },
        _ => error_response(id, METHOD_NOT_FOUND, &format!("method not found: {method}")),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str();
    let version = asked.filter(|v| SUPPORTED_VERSIONS.contains(v)).unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        // The name is what configured agents know the server by; the title is what people read.
        "serverInfo": {"name": "req-studio", "title": "DntRequest", "version": env!("CARGO_PKG_VERSION")},
    })
}

fn tool_list() -> Value {
    let tools: Vec<Value> = default_registry()
        .tools()
        .iter()
        .map(|t| json!({"name": t.name(), "description": t.description(), "inputSchema": with_project_argument(t.parameters())}))
        .collect();
    json!({"tools": tools})
}

/// The tool behind the checks on its arguments and results, with what it changed.
fn run_tool(ctx: &ToolContext, gate: Option<&ToolGate>, name: &str, arguments: &Value) -> (Result<Value>, Option<UndoPlace>) {
    let Some(gate) = gate.filter(|_| is_write_tool(name)) else {
        return (run_gated(ctx, name, arguments, |arguments| default_registry().run(ctx, name, arguments)), None);
    };
    let mut changes = Vec::new();
    let result = run_gated(ctx, name, arguments, |arguments| {
        let (result, made) = run_captured(ctx, name, arguments)?;
        // Nobody was asked. Without the secrets there are no words, but the change can still be taken back.
        if let (None, Ok(mask)) = (ctx.agent.summary(), workspace_secrets(&ctx.workspace)) {
            ctx.agent.note_summary(&summary_of_changes(SummaryPlace { ws: &ctx.workspace, mask: &mask, environments: &ctx.environments }, &made));
        }
        changes = made;
        Ok(result)
    });
    let undo = (!changes.is_empty()).then(|| {
        let mut journal = gate.journal.lock().unwrap_or_else(PoisonError::into_inner);
        UndoPlace { turn: journal.record_call(ctx.workspace.root(), changes, ctx.agent.summary().unwrap_or_default()), journal: journal.id().to_string() }
    });
    (result, undo)
}

/// A failing or refused tool is a normal result with `isError`, so the model can read why.
fn call_tool(context: ContextOf, gate: Option<&ToolGate>, name: &str, arguments: &Value) -> Value {
    let mut arguments = if arguments.is_null() { json!({}) } else { arguments.clone() };
    let (at_ms, started) = (now_ms(), Instant::now());
    let mut refused = false;
    let ctx = take_project(&mut arguments).and_then(|project| context_of_call(context, name, project.as_deref()));
    // Without one project there is nobody to ask about it, and the row in the activity log belongs to none.
    if let (Err(_), Some(log)) = (&ctx, gate.and_then(|gate| gate.log.as_ref())) {
        record_without_project(log, name, at_ms, started.elapsed());
    }
    let result = ctx.and_then(|ctx| recorded(&ctx, name, &arguments, |ctx| match gate.map(|g| g.pass(ctx, name, &arguments)).transpose() {
        Err(reason) => {
            refused = true;
            (Err(reason), None)
        }
        Ok(passed) => {
            let Passed { _changing, replaces, moved } = passed.unwrap_or_default();
            let done = match replaces {
                Some(secrets) => run_tool(&with_confirmed_replacement(ctx, secrets), gate, name, &arguments),
                None => run_tool(ctx, gate, name, &arguments),
            };
            if let Some(moved) = moved.filter(|_| done.0.is_ok()) {
                moved.note(ctx);
            }
            done
        }
    }));
    let (text, outcome) = match result {
        Ok(result) => (format!("{result:#}"), CallOutcome::Ok),
        Err(error) => (format!("{error:#}"), if refused { CallOutcome::Denied } else { CallOutcome::Error }),
    };
    if let Some(gate) = gate {
        gate.calls.push(ToolCall { at_ms, tool: name.to_string(), outcome, duration_ms: started.elapsed().as_millis() as u64 });
    }
    json!({"content": [{"type": "text", "text": text}], "isError": outcome != CallOutcome::Ok})
}
