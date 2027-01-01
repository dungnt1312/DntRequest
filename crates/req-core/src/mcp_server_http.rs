//! Loopback HTTP listener of the MCP server (`POST /mcp`, JSON answers). Every request must carry
//! the bearer token; requests from foreign web origins are refused. Headers are checked before a
//! single byte of the body is read, and a body over the limit is never read.

use crate::api_tool_registry::ToolContext;
use crate::chat_write_session::SharedJournal;
use crate::mcp_action_question::{ConfirmAction, refuse_all};
use crate::mcp_call_log::McpCallLog;
use crate::mcp_http_connection::{Connection, Head};
use crate::mcp_client_sessions::{McpSessions, SESSION_HEADER};
use crate::mcp_jsonrpc::{PARSE_ERROR, error_response};
use crate::mcp_server::{ToolGate, handle_gated_message};
use crate::mcp_session_allow::SessionAllows;
use crate::mcp_tool_permissions::McpPermissions;
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Connections served at once; more are closed unanswered.
const MAX_CONNECTIONS: usize = 64;

pub struct McpServerOptions {
    pub port: u16,
    pub token: String,
    pub permissions: McpPermissions,
    /// Asked for groups set to Ask.
    pub confirm: ConfirmAction,
    /// What the user has allowed until the app closes; kept when the server is started again.
    pub session_allows: SessionAllows,
    pub calls: Arc<McpCallLog>,
    /// Where the changes of the agents are kept, so that the user can take them back.
    pub journal: SharedJournal,
    /// For the calls that name no open project; the others are noted where their context says.
    pub log: Option<Arc<RequestLog>>,
}

impl McpServerOptions {
    /// Default permissions and nobody to ask.
    pub fn new(port: u16, token: impl Into<String>) -> Self {
        Self { port, token: token.into(), permissions: McpPermissions::default(), confirm: refuse_all(), session_allows: Default::default(), calls: Default::default(), journal: Default::default(), log: None }
    }
}

/// The context of a call that names this project (or none): `mcp_call_target::chosen_project`.
pub type ContextFactory = Arc<dyn Fn(Option<&str>) -> Result<ToolContext> + Send + Sync>;

struct Settings {
    token: String,
    gate: ToolGate,
    context: ContextFactory,
    sessions: McpSessions,
}

/// Running server; dropping it stops the listener.
pub struct McpServerHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl McpServerHandle {
    /// The bound port (useful when started with port 0).
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The address actually bound, always loopback.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        Some(self.addr)
    }
}

impl Drop for McpServerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the blocked `accept`; if that fails the thread is left to end with the process.
        if TcpStream::connect_timeout(&self.addr, Duration::from_secs(1)).is_ok()
            && let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            crate::error_log::note("the MCP server thread ended unexpectedly");
        }
    }
}

pub fn start_mcp_server(opts: McpServerOptions, ctx_factory: ContextFactory) -> Result<McpServerHandle> {
    ensure!(!opts.token.is_empty(), "the MCP server needs a token");
    let listener = TcpListener::bind(("127.0.0.1", opts.port)).with_context(|| format!("couldn't open port {} for the MCP server", opts.port))?;
    let addr = listener.local_addr().context("couldn't read the MCP server's port")?;
    let stop = Arc::new(AtomicBool::new(false));
    let gate = ToolGate { permissions: opts.permissions, confirm: opts.confirm, session_allows: opts.session_allows, calls: opts.calls, journal: opts.journal, log: opts.log };
    let settings = Arc::new(Settings { token: opts.token, gate, context: ctx_factory, sessions: McpSessions::default() });
    let stopped = stop.clone();
    let open = Arc::new(AtomicUsize::new(0));
    let thread = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = stream else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                open.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let (settings, open) = (settings.clone(), open.clone());
            // One thread per request: a slow `send_request` must not hold up the others.
            std::thread::spawn(move || {
                // Given back also when serving panics.
                let _slot = Slot(open);
                serve(stream, &settings);
            });
        }
    });
    Ok(McpServerHandle { addr, stop, thread: Some(thread) })
}

/// One of the `MAX_CONNECTIONS`.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn local_origin(origin: &str) -> bool {
    reqwest::Url::parse(origin).is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1")))
}

/// Compares without stopping at the first differing byte (only the length can leak).
fn same_secret(given: &str, expected: &str) -> bool {
    given.len() == expected.len() && given.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// The body length to read, or the status to refuse with. Looks at headers only.
fn accept(head: &Head, token: &str) -> Result<usize, u16> {
    if !head.all("origin").all(local_origin) {
        return Err(403);
    }
    if head.path.split('?').next() != Some("/mcp") {
        return Err(404);
    }
    let authorized = head
        .first("authorization")
        .and_then(|value| value.split_once(' '))
        .is_some_and(|(scheme, given)| scheme.eq_ignore_ascii_case("bearer") && same_secret(given.trim(), token));
    if !authorized {
        return Err(401);
    }
    if head.method != "POST" {
        return Err(405);
    }
    // Chunked bodies have no length to check up front; MCP clients send one.
    if head.first("transfer-encoding").is_some() {
        return Err(411);
    }
    let mut lengths = head.all("content-length");
    let (Some(length), None) = (lengths.next(), lengths.next()) else { return Err(411) };
    let length: u64 = length.parse().map_err(|_| 400u16)?;
    usize::try_from(length).ok().filter(|&n| n <= MAX_BODY_BYTES).ok_or(413)
}

fn serve(stream: TcpStream, settings: &Settings) {
    let Ok(mut connection) = Connection::new(stream) else { return };
    let Some(head) = connection.read_head() else { return connection.respond(400, &[], b"") };
    let length = match accept(&head, &settings.token) {
        Ok(length) => length,
        Err(405) => return connection.respond(405, &[("Allow", "POST")], b""),
        Err(401) => return connection.respond(401, &[("WWW-Authenticate", "Bearer")], b""),
        Err(status) => return connection.respond(status, &[], b""),
    };
    let expects = head.first("expect").is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
    let Some(body) = connection.read_body(length, expects) else { return connection.respond(400, &[], b"") };
    let json_type = [("Content-Type", "application/json")];
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        let error = error_response(&Value::Null, PARSE_ERROR, "parse error").to_string();
        return connection.respond(400, &json_type, error.as_bytes());
    };
    // One that is not known (any more) is served without a name: it never decided anything.
    let session = head.first(&SESSION_HEADER.to_ascii_lowercase()).and_then(|id| settings.sessions.find(id));
    let context = |project: Option<&str>| {
        let mut ctx = (settings.context)(project)?;
        // The Delete group has already decided (and asked, when set to Ask) before a tool runs.
        ctx.confirm_delete = Arc::new(|_| true);
        if let Some(session) = &session {
            (ctx.agent.client, ctx.agent.session) = (session.client.clone(), Some(session.short.clone()));
        }
        Ok(ctx)
    };
    match handle_gated_message(&message, &context, &settings.gate) {
        Some(answer) => {
            // Without an id the client goes on, only nameless.
            let session = (message["method"] == "initialize").then(|| settings.sessions.start(&message["params"]["clientInfo"]).ok()).flatten();
            let headers: Vec<(&str, &str)> = json_type.into_iter().chain(session.as_deref().map(|id| (SESSION_HEADER, id))).collect();
            connection.respond(200, &headers, answer.to_string().as_bytes())
        }
        None => connection.respond(202, &[], b""),
    }
}
