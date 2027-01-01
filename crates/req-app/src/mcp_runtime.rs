//! MCP in both directions, as app-wide state (a GPUI global):
//! - client: the hub of the owner's external MCP servers (`mcp-servers.json`), connected on a
//!   background thread; the AI chat adds their tools to its own.
//! - server: the app's own tools offered to other agents on `127.0.0.1:<port>/mcp` while the owner
//!   has switched it on. Its tool calls read `SharedProjects`, which `AppRoot` keeps current.

use gpui_kit::*;
use req_core::api_tool_registry::ToolContext;
use req_core::chat_write_session::SharedJournal;
use req_core::mcp_call_log::McpCallLog;
use req_core::mcp_call_target::{OpenProjectForAgents, chosen_project};
use req_core::mcp_client_hub::{McpHub, ServerState};
use req_core::mcp_server::{ContextFactory, McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::mcp_server_config_store::load_mcp_servers;
use req_core::mcp_session_allow::SessionAllows;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::workspace_store::Workspace;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// The projects of all panels, as the MCP server threads may read them. Which one is focused is not in it: the user
/// clicks elsewhere between two calls of an agent.
#[derive(Default)]
pub struct SharedProjects {
    pub open: Vec<OpenProjectForAgents>,
}

pub struct McpRuntime {
    pub hub: Arc<McpHub>,
    /// Servers being connected right now.
    pub connecting: HashSet<String>,
    /// Counts the connection changes; the result of an overtaken one is dropped.
    generation: u64,
    pub shared: Arc<Mutex<SharedProjects>>,
    /// Tool calls made through the app's own server.
    pub calls: Arc<McpCallLog>,
    /// What MCP agents changed in this run of the app, to be taken back from "Agent activity".
    pub journal: SharedJournal,
    /// What the user allowed with "Allow for this session"; gone with the app.
    pub session_allows: SessionAllows,
    server: Option<McpServerHandle>,
    pub server_error: Option<String>,
}

impl Global for McpRuntime {}

impl McpRuntime {
    pub fn server_port(&self) -> Option<u16> {
        self.server.as_ref().map(|s| s.port())
    }
}

/// Installs the global and starts connecting the configured servers.
pub fn init(cx: &mut App) {
    // Flagged tools ask in the one prompt; chat is the only caller of them.
    let hub = McpHub::default().with_gate(crate::send_question_queue::action_confirmer(cx, None));
    cx.set_global(McpRuntime {
        hub: Arc::new(hub),
        connecting: HashSet::new(),
        generation: 0,
        shared: Default::default(),
        calls: Default::default(),
        journal: Default::default(),
        session_allows: Default::default(),
        server: None,
        server_error: None,
    });
    apply_servers(None, cx);
}

/// Server processes stop when the last hub using them is dropped: not on the UI thread.
fn replace_hub(hub: McpHub, cx: &mut App) {
    let old = std::mem::replace(&mut cx.global_mut::<McpRuntime>().hub, Arc::new(hub));
    cx.background_spawn(async move { drop(old) }).detach();
}

/// Makes the hub match `mcp-servers.json`: switches at once, then new, changed and `reconnect`
/// servers are connected off the UI thread.
pub fn apply_servers(reconnect: Option<String>, cx: &mut App) {
    let configs = load_mcp_servers();
    let runtime = cx.global_mut::<McpRuntime>();
    runtime.generation += 1;
    let generation = runtime.generation;
    let hub = runtime.hub.with_policy(&configs);
    runtime.connecting = configs
        .iter()
        .filter(|c| c.enabled && (reconnect.as_deref() == Some(c.name.as_str()) || matches!(hub.state(&c.name), None | Some(ServerState::Off))))
        .map(|c| c.name.clone())
        .collect();
    replace_hub(hub, cx);
    cx.refresh_windows();

    let previous = cx.global::<McpRuntime>().hub.clone();
    let task = cx.background_spawn(async move { previous.apply(&configs, reconnect.as_deref()) });
    cx.spawn(async move |cx| {
        let hub = task.await;
        cx.update(|cx| {
            if cx.global::<McpRuntime>().generation != generation {
                cx.background_spawn(async move { drop(hub) }).detach();
                return;
            }
            // Switches flipped while connecting are not lost.
            replace_hub(hub.with_policy(&load_mcp_servers()), cx);
            cx.global_mut::<McpRuntime>().connecting.clear();
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Starts, restarts or stops the app's own MCP server to match the settings.
pub fn apply_server_settings(enabled: bool, port: u16, token: &str, permissions: McpPermissions, cx: &mut App) {
    // The prompt over the main window; no window to ask in means "no".
    let confirm_send = crate::send_question_queue::confirmer(cx, None);
    let confirm = crate::send_question_queue::action_confirmer(cx, None);
    let log = crate::request_log_service::handle(cx).log();
    let runtime = cx.global_mut::<McpRuntime>();
    // Dropping the handle stops the old listener before the port is bound again.
    runtime.server = None;
    runtime.server_error = None;
    if enabled {
        let shared = runtime.shared.clone();
        let calls = runtime.calls.clone();
        let unplaced = log.clone();
        let journal = runtime.journal.clone();
        let session_allows = runtime.session_allows.clone();
        let factory: ContextFactory = Arc::new(move |named| {
            // A copy: the panels may change while the call runs.
            let open = shared.lock().unwrap_or_else(|e| e.into_inner()).open.clone();
            let (workspace, environments) = if open.is_empty() && named.is_none() {
                // An empty scratch folder, so tool calls answer "nothing here".
                (Workspace::open(std::env::temp_dir().join("req-studio-empty-workspace"))?, Default::default())
            } else {
                let project = chosen_project(&open, named)?;
                (project.workspace.clone(), project.environments())
            };
            Ok(ToolContext {
                workspace,
                environments,
                confirm_delete: Arc::new(|_| false),
                caller: req_core::caller_policy::Caller::Mcp,
                confirm_send: confirm_send.clone(),
                log: log.clone(),
                cancel: None,
                agent: req_core::agent_call_trail::AgentCall::default().among_projects(open),
            })
        });
        let start = || {
            let options = McpServerOptions { port, token: token.to_string(), permissions, confirm: confirm.clone(), session_allows: session_allows.clone(), calls: calls.clone(), journal: journal.clone(), log: unplaced.clone() };
            start_mcp_server(options, factory.clone())
        };
        // The listener just dropped may hold the port for a moment longer: retry briefly.
        let mut result = start();
        for _ in 0..10 {
            if result.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            result = start();
        }
        match result {
            Ok(handle) => runtime.server = Some(handle),
            Err(err) => {
                let taken = crate::profiles::mcp_port_holder::why_taken(&crate::profiles::profiles_state::get(cx).store, port);
                cx.global_mut::<McpRuntime>().server_error = Some(taken.unwrap_or_else(|| format!("{err:#}")));
            }
        }
    }
    cx.refresh_windows();
}

/// 32 hex characters from the OS random source.
pub fn new_token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).expect("OS random source");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would pull in GPUI's own `test` attribute.
    use super::new_token;

    #[test]
    fn tokens_are_32_hex_and_differ() {
        let (a, b) = (new_token(), new_token());
        assert!(a.len() == 32 && a.chars().all(|c| c.is_ascii_hexdigit()) && a != b);
    }
}
