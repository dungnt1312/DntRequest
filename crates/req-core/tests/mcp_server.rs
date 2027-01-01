//! The MCP server: message handling, and the HTTP listener with its security checks.

use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::{Access, Caller};
use req_core::item_path::ItemPath;
use req_core::mcp_action_question::{ActionQuestion, ConfirmAction};
use req_core::mcp_call_log::{CallOutcome, McpCallLog, ToolCall};
use req_core::mcp_server::{McpServerHandle, McpServerOptions, handle_mcp_message, start_mcp_server};
use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};
use req_core::request_model::RequestDoc;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};

const TOKEN: &str = "test-token";

struct Fixture {
    dir: PathBuf,
    workspace: Workspace,
}

impl Fixture {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("req-mcpsrv-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        let workspace = Workspace::open(&dir).unwrap();
        workspace.write_request(&ItemPath::parse("c/r").unwrap(), &RequestDoc::default()).unwrap();
        Self { dir, workspace }
    }

    fn context(&self) -> ToolContext {
        ToolContext { workspace: self.workspace.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| true), caller: Caller::Mcp, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() }
    }

    fn start(&self) -> McpServerHandle {
        self.start_with(McpServerOptions::new(0, TOKEN))
    }

    fn start_with(&self, options: McpServerOptions) -> McpServerHandle {
        let mut ctx = self.context();
        // The server itself must override this.
        ctx.confirm_delete = Arc::new(|_| false);
        start_mcp_server(options, Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn message(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})
}

fn post(server: &McpServerHandle, headers: &[(&str, &str)], body: String) -> (u16, String) {
    let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
    let mut request = client.post(format!("http://127.0.0.1:{}/mcp", server.port())).body(body);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().unwrap();
    (response.status().as_u16(), response.text().unwrap())
}

fn bearer() -> String {
    format!("Bearer {TOKEN}")
}

#[test]
fn server_initialize_tools_list_tools_call() {
    let f = Fixture::new();
    let ctx = f.context();
    let call = |method: &str, params: Value| handle_mcp_message(&message(method, params), &ctx).unwrap();
    let hello = call("initialize", json!({"protocolVersion": "2025-03-26"}));
    assert_eq!(hello["id"], 7);
    assert_eq!(hello["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(hello["result"]["serverInfo"]["name"], "req-studio");
    assert_eq!(hello["result"]["serverInfo"]["title"], "DntRequest");
    assert_eq!(hello["result"]["capabilities"], json!({"tools": {}}));
    assert_eq!(call("initialize", json!({"protocolVersion": "1999-01-01"}))["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(call("ping", json!({}))["result"], json!({}));
    let tools = call("tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 40);
    assert_eq!(tools["result"]["tools"][0]["inputSchema"]["type"], "object");

    let ok = call("tools/call", json!({"name": "read_request", "arguments": {"path": "c/r"}}));
    assert_eq!(ok["result"]["isError"], false);
    let text: Value = serde_json::from_str(ok["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text["request"]["method"], "GET");
    let failed = call("tools/call", json!({"name": "read_request", "arguments": {"path": "../x"}}));
    assert_eq!(failed["result"]["isError"], true);
    assert!(failed.get("error").is_none());
    assert_eq!(call("tools/call", json!({"name": "nope"}))["error"]["code"], -32602);
}

#[test]
fn notification_returns_none() {
    let ctx = Fixture::new();
    assert!(handle_mcp_message(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &ctx.context()).is_none());
    assert!(handle_mcp_message(&json!({"jsonrpc": "2.0", "id": 1, "result": {}}), &ctx.context()).is_none());
    let server = ctx.start();
    let body = json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string();
    assert_eq!(post(&server, &[("Authorization", &bearer())], body), (202, String::new()));
}

#[test]
fn unknown_method_is_jsonrpc_error_32601() {
    let f = Fixture::new();
    let reply = handle_mcp_message(&message("resources/list", json!({})), &f.context()).unwrap();
    assert_eq!(reply["error"]["code"], -32601);
}

#[test]
fn server_rejects_missing_or_wrong_token_401() {
    let f = Fixture::new();
    let server = f.start();
    let body = message("ping", json!({})).to_string();
    for headers in [&[][..], &[("Authorization", "Bearer test-tokeN")], &[("Authorization", "Bearer test-token-long")], &[("Authorization", TOKEN)]] {
        assert_eq!(post(&server, headers, body.clone()).0, 401, "{headers:?}");
    }
    assert_eq!(post(&server, &[("Authorization", &bearer())], body).0, 200);
}

#[test]
fn server_rejects_foreign_origin_403() {
    let f = Fixture::new();
    let server = f.start();
    let body = message("ping", json!({})).to_string();
    let auth = bearer();
    for origin in ["http://evil.example", "http://localhost.evil.example", "http://127.0.0.1@evil.example", "null"] {
        assert_eq!(post(&server, &[("Authorization", &auth), ("Origin", origin)], body.clone()).0, 403, "{origin}");
    }
    for origin in ["http://localhost:3000", "http://127.0.0.1"] {
        assert_eq!(post(&server, &[("Authorization", &auth), ("Origin", origin)], body.clone()).0, 200, "{origin}");
    }
}

#[test]
fn server_refuses_get_and_bad_bodies() {
    let f = Fixture::new();
    let server = f.start();
    let auth = bearer();
    let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
    let get = client.get(format!("http://127.0.0.1:{}/mcp", server.port())).header("Authorization", &auth).send().unwrap();
    assert_eq!(get.status().as_u16(), 405);
    assert_eq!(post(&server, &[("Authorization", &auth)], "{oops".into()).0, 400);
}

/// Sends only a head (and a few bytes) and reads the answer: the server must not wait for, or make
/// room for, the body that was declared.
fn raw(server: &McpServerHandle, head: String) -> String {
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", server.port())).unwrap();
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
    socket.write_all(head.as_bytes()).unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn oversized_bodies_are_refused_without_being_read() {
    let f = Fixture::new();
    let server = f.start();
    let auth = format!("Authorization: {}\r\n", bearer());
    let declared = |auth: &str, length: u64| format!("POST /mcp HTTP/1.1\r\nHost: x\r\n{auth}Content-Length: {length}\r\n\r\nhi");
    let started = std::time::Instant::now();
    for length in [1024 * 1024 + 1, 64 * 1024 * 1024, 1_000_000_000_000_000] {
        assert!(raw(&server, declared(&auth, length)).starts_with("HTTP/1.1 413 "), "{length}");
        // Without the token the size does not even matter.
        assert!(raw(&server, declared("", length)).starts_with("HTTP/1.1 401 "), "{length}");
    }
    let chunked = format!("POST /mcp HTTP/1.1\r\nHost: x\r\n{auth}Transfer-Encoding: chunked\r\n\r\n");
    assert!(raw(&server, chunked).starts_with("HTTP/1.1 411 "));
    let endless = format!("POST /mcp HTTP/1.1\r\nX: {}", "y".repeat(20_000));
    assert!(raw(&server, endless).starts_with("HTTP/1.1 400 "));
    assert!(started.elapsed() < std::time::Duration::from_secs(12));
    assert_eq!(post(&server, &[("Authorization", &bearer())], message("ping", json!({})).to_string()).0, 200);
}

#[test]
fn expect_continue_is_answered_after_the_token_check() {
    let f = Fixture::new();
    let server = f.start();
    let body = message("ping", json!({})).to_string();
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: {}\r\nExpect: 100-continue\r\nContent-Length: {}\r\n\r\n{body}",
        bearer(),
        body.len()
    );
    let answer = raw(&server, request);
    assert!(answer.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 "), "{answer}");
}

#[test]
fn server_binds_loopback_only() {
    let f = Fixture::new();
    let server = f.start();
    let addr = server.local_addr().unwrap();
    assert!(addr.ip().is_loopback());
    assert_eq!(addr.port(), server.port());
    drop(server);
    // Dropping stops the listener; the socket closes on tiny_http's own thread shortly after.
    let closed = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::net::TcpListener::bind(addr).is_ok()
    });
    assert!(closed);
}

fn call(server: &McpServerHandle, tool: &str, arguments: Value) -> (String, bool) {
    let body = message("tools/call", json!({"name": tool, "arguments": arguments})).to_string();
    let (status, reply) = post(server, &[("Authorization", &bearer())], body);
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_str(&reply).unwrap();
    (reply["result"]["content"][0]["text"].as_str().unwrap().to_string(), reply["result"]["isError"].as_bool().unwrap())
}

/// Options that record what was asked and answer `yes`.
fn asking(permissions: McpPermissions, yes: bool) -> (McpServerOptions, Arc<Mutex<Vec<ActionQuestion>>>, Arc<McpCallLog>) {
    let asked: Arc<Mutex<Vec<ActionQuestion>>> = Default::default();
    let calls: Arc<McpCallLog> = Default::default();
    let seen = asked.clone();
    let confirm: ConfirmAction = Arc::new(move |q| {
        seen.lock().unwrap().push(q.clone());
        yes
    });
    (McpServerOptions { permissions, confirm, calls: calls.clone(), ..McpServerOptions::new(0, TOKEN) }, asked, calls)
}

#[test]
fn strict_reads_and_sends_run_write_asks_delete_is_denied() {
    let f = Fixture::new();
    let path = ItemPath::parse("c/r").unwrap();
    let (options, asked, calls) = asking(McpPermissions::STRICT, false);
    let server = f.start_with(options);
    assert!(!call(&server, "read_request", json!({"path": "c/r"})).1);
    assert!(asked.lock().unwrap().is_empty());

    let (text, failed) = call(&server, "create_folder", json!({"path": "c/new"}));
    assert!(failed && text.contains("refused by the user"), "{text}");
    assert!(!f.workspace.exists(&ItemPath::parse("c/new").unwrap()));
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(asked.lock().unwrap()[0].caller, Caller::Mcp);
    assert!(asked.lock().unwrap()[0].action.contains("c/new"));

    let (text, failed) = call(&server, "delete_item", json!({"path": "c/r"}));
    assert!(failed && text.contains("Delete tools are denied"), "{text}");
    assert!(f.workspace.exists(&path));
    // Deny never asks.
    assert_eq!(asked.lock().unwrap().len(), 1);

    let noted: Vec<(String, CallOutcome)> = calls.recent().into_iter().map(|c| (c.tool, c.outcome)).collect();
    assert_eq!(noted, [("delete_item".into(), CallOutcome::Denied), ("create_folder".into(), CallOutcome::Denied), ("read_request".into(), CallOutcome::Ok)]);
}

#[test]
fn by_default_nothing_is_asked_and_a_delete_goes_to_the_trash() {
    let f = Fixture::new();
    let (options, asked, _) = asking(McpPermissions::default(), false);
    let server = f.start_with(options);
    for (tool, arguments) in [("read_request", json!({"path": "c/r"})), ("create_folder", json!({"path": "c/new"})), ("delete_item", json!({"path": "c/r"}))] {
        let (text, failed) = call(&server, tool, arguments);
        assert!(!failed, "{tool}: {text}");
    }
    assert!(asked.lock().unwrap().is_empty() && !f.workspace.exists(&ItemPath::parse("c/r").unwrap()));
    assert!(!req_core::workspace_trash::list_trash(&f.workspace).unwrap().is_empty());
}

#[test]
fn ask_runs_the_tool_after_a_yes_and_deny_read_blocks_reading() {
    let f = Fixture::new();
    let path = ItemPath::parse("c/r").unwrap();
    let permissions = McpPermissions { read: Access::Deny, delete: Access::Ask, ..Default::default() };
    let (options, asked, _) = asking(permissions, true);
    let server = f.start_with(options);
    let (text, failed) = call(&server, "read_request", json!({"path": "c/r"}));
    assert!(failed && text.contains("Read tools are denied"), "{text}");
    assert!(!call(&server, "delete_item", json!({"path": "c/r"})).1);
    assert!(!f.workspace.exists(&path));
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn every_tool_of_the_registry_has_a_group() {
    for name in default_registry().names() {
        assert!(ToolGroup::listed(name).is_some(), "{name} needs a permission group");
    }
}

#[test]
fn call_log_keeps_the_last_fifty() {
    let calls = McpCallLog::default();
    for n in 0..60 {
        calls.push(ToolCall { at_ms: n, tool: "ping".into(), outcome: CallOutcome::Ok, duration_ms: 0 });
    }
    let recent = calls.recent();
    assert_eq!((recent.len(), recent[0].at_ms, recent[49].at_ms), (50, 59, 10));
}
