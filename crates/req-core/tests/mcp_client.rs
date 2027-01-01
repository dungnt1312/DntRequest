//! The MCP client against the real fixture process and real local HTTP servers.

use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Access;
use req_core::mcp_client::McpClient;
use req_core::mcp_client_hub::McpHub;
use req_core::mcp_server::{McpServerOptions, start_mcp_server};
use req_core::mcp_server_config_store::{McpServerConfig, McpTransport, load_mcp_servers, save_mcp_servers};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Held by every test: they read or set env vars (timeout override, data dir).
static ENV_LOCK: Mutex<()> = Mutex::new(());
const FIXTURE: &str = env!("CARGO_BIN_EXE_req_mcp_echo_fixture");

fn lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn config(name: &str, transport: McpTransport) -> McpServerConfig {
    McpServerConfig::new(name, transport)
}

fn stdio(name: &str, command: &str, args: &[&str]) -> McpServerConfig {
    let env = BTreeMap::from([("ECHO_PREFIX".to_string(), "> ".to_string())]);
    config(name, McpTransport::Stdio { command: command.into(), args: args.iter().map(|a| a.to_string()).collect(), env })
}

fn http(name: &str, url: String, token: &str) -> McpServerConfig {
    let headers = BTreeMap::from([("Authorization".to_string(), format!("Bearer {token}"))]);
    config(name, McpTransport::Http { url, headers })
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("req-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn stdio_client_lists_and_calls() {
    let _lock = lock();
    let client = McpClient::connect(&stdio("echo", FIXTURE, &[])).unwrap();
    assert_eq!(client.tools().len(), 1);
    assert_eq!(client.tools()[0].name, "echo");
    assert_eq!(client.tools()[0].input_schema["type"], "object");
    let result = client.call("echo", &json!({"text": "xin ch\u{e0}o"})).unwrap();
    assert_eq!(result["content"][0]["text"], "> xin ch\u{e0}o");
    assert_eq!(client.call("echo", &json!({"text": "fail"})).unwrap()["isError"], true);
}

/// `npx` and friends are `.cmd` scripts found on PATH.
#[cfg(windows)]
#[test]
fn stdio_command_resolves_to_a_batch_script() {
    let _lock = lock();
    let dir = temp_dir("batch dir");
    std::fs::write(dir.join("echo-wrapper.cmd"), format!("@echo off\r\n\"{FIXTURE}\" %*\r\n")).unwrap();
    let mut cfg = stdio("wrapped", "echo-wrapper", &["a&b"]);
    if let McpTransport::Stdio { env, .. } = &mut cfg.transport {
        env.insert("PATH".into(), dir.display().to_string());
    }
    let client = McpClient::connect(&cfg).unwrap();
    assert_eq!(client.call("echo", &json!({"text": "x"})).unwrap()["content"][0]["text"], "> x");
    drop(client);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stdio_server_that_exits_gives_error_fast() {
    let _lock = lock();
    let started = Instant::now();
    assert!(McpClient::connect(&stdio("gone", FIXTURE, &["--exit"])).is_err());
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(McpClient::connect(&stdio("missing", "req-studio-no-such-command", &[])).is_err());
}

#[test]
fn stdio_server_silent_times_out() {
    let _lock = lock();
    // SAFETY: every test of this binary holds ENV_LOCK while it reads or writes env vars.
    unsafe { std::env::set_var("REQ_STUDIO_MCP_CONNECT_TIMEOUT_MS", "500") };
    let started = Instant::now();
    let error = McpClient::connect(&stdio("quiet", FIXTURE, &["--silent"])).err().map(|e| format!("{e:#}"));
    // SAFETY: as above.
    unsafe { std::env::remove_var("REQ_STUDIO_MCP_CONNECT_TIMEOUT_MS") };
    assert!(error.unwrap().contains("didn't answer"));
    assert!(started.elapsed() >= Duration::from_millis(500) && started.elapsed() < Duration::from_secs(8));
}

#[test]
fn http_client_lists_and_calls() {
    let _lock = lock();
    let dir = temp_dir("http");
    let workspace = Workspace::open(&dir).unwrap();
    let factory: req_core::mcp_server::ContextFactory =
        Arc::new(move |_| Ok(ToolContext { workspace: workspace.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: req_core::caller_policy::Caller::Mcp, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() }));
    let options = McpServerOptions { permissions: McpPermissions { write: Access::Allow, ..Default::default() }, ..McpServerOptions::new(0, "tok") };
    let server = start_mcp_server(options, factory).unwrap();
    let url = format!("http://127.0.0.1:{}/mcp", server.port());

    let client = McpClient::connect(&http("self", url.clone(), "tok")).unwrap();
    assert_eq!(client.tools().len(), 40);
    let saved = client.call("save_request", &json!({"path": "c/r", "request": {"url": "http://a.test"}})).unwrap();
    assert_eq!(saved["isError"], false);
    let read = client.call("read_request", &json!({"path": "c/r"})).unwrap();
    assert!(read["content"][0]["text"].as_str().unwrap().contains("http://a.test"));
    assert!(McpClient::connect(&http("bad", url, "wrong")).err().map(|e| format!("{e:#}")).unwrap().contains("401"));
    let _ = std::fs::remove_dir_all(dir);
}

/// Answers every request as an SSE stream that stays open, and insists on the session and
/// protocol headers after `initialize`.
fn sse_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        let mut open = Vec::new();
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let message: Value = serde_json::from_str(&body).unwrap();
            let header = |name: &'static str| request.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string());
            let initialized = message["method"] != "initialize";
            if initialized && (header("Mcp-Session-Id").as_deref() != Some("s-1") || header("MCP-Protocol-Version").as_deref() != Some("2025-06-18")) {
                let _ = request.respond(tiny_http::Response::empty(400));
                continue;
            }
            if message.get("id").is_none() {
                let _ = request.respond(tiny_http::Response::empty(202));
                continue;
            }
            let result = match message["method"].as_str().unwrap() {
                "initialize" => json!({"protocolVersion": "2025-06-18"}),
                "tools/list" => json!({"tools": [{"name": "ping.me"}]}),
                _ => json!({"content": [{"type": "text", "text": "pong"}, {"type": "image"}]}),
            };
            let answer = json!({"jsonrpc": "2.0", "id": message["id"], "result": result});
            let events = format!(
                ": hi\r\n\r\nevent: message\r\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\"}}\r\n\r\ndata: {answer}\r\n\r\n"
            );
            // Chunked by hand and never finished: the client must not wait for the end.
            let mut writer = request.into_writer();
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nMcp-Session-Id: s-1\r\nTransfer-Encoding: chunked\r\n\r\n";
            let _ = write!(writer, "{head}{:x}\r\n{events}\r\n", events.len());
            let _ = writer.flush();
            open.push(writer);
        }
    });
    url
}

#[test]
fn sse_framed_response_is_parsed() {
    let _lock = lock();
    let started = Instant::now();
    let (hub, errors) = McpHub::connect_all(&[http("sse", sse_server(), "t")]);
    assert_eq!(errors, []);
    let definitions = hub.definitions();
    assert_eq!(definitions[0]["function"]["name"], "mcp__sse__ping_me");
    assert_eq!(definitions[0]["function"]["parameters"], json!({"type": "object", "properties": {}}));
    let result = hub.call("mcp__sse__ping_me", &json!({})).unwrap();
    assert_eq!(result["is_error"], false);
    assert!(result["text"].as_str().unwrap().starts_with("pong\n["));
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn hub_prefixes_names_and_routes() {
    let _lock = lock();
    let long = "x".repeat(80);
    let mut off = stdio("off", FIXTURE, &[]);
    off.enabled = false;
    let cfgs = [stdio("my server.1", FIXTURE, &[]), stdio("my server 1", FIXTURE, &[]), stdio(&long, FIXTURE, &[]), off];
    let (hub, errors) = McpHub::connect_all(&cfgs);
    assert_eq!(errors, []);
    let names: Vec<String> = hub.definitions().iter().map(|d| d["function"]["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names[..2], ["mcp__my_server_1__echo", "mcp__my_server_1__echo_2"]);
    assert_eq!(names[2].len(), 64);
    assert_eq!(names.len(), 3);
    assert!(names.iter().all(|n| hub.owns(n)));
    assert!(!hub.owns("list_items"));
    assert_eq!(hub.call(&names[2], &json!({"text": "a"})).unwrap(), json!({"text": "> a", "is_error": false}));
    let big = hub.call(&names[0], &json!({"text": "y".repeat(30_000)})).unwrap();
    assert_eq!(big["text"].as_str().unwrap().len(), 20_000);
    assert!(hub.call("mcp__nobody__echo", &json!({})).is_err());
    assert_eq!(hub.status().len(), 3);
}

#[test]
fn hub_reports_failed_server_and_keeps_others() {
    let _lock = lock();
    let (hub, errors) = McpHub::connect_all(&[stdio("bad", FIXTURE, &["--exit"]), stdio("good", FIXTURE, &[])]);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, "bad");
    assert_eq!(hub.status(), [("good".to_string(), 1)]);
    assert!(hub.owns("mcp__good__echo"));
}

#[test]
fn server_config_roundtrip_and_a_broken_file_loses_nothing() {
    let _lock = lock();
    let dir = temp_dir("config");
    // SAFETY: every test of this binary holds ENV_LOCK while it reads or writes env vars.
    unsafe { std::env::set_var("REQ_STUDIO_DATA_DIR", &dir) };
    assert!(load_mcp_servers().is_empty());
    let servers = vec![stdio("a", "npx", &["-y", "pkg"]), http("b", "http://127.0.0.1:1/mcp".into(), "t")];
    save_mcp_servers(&servers).unwrap();
    assert_eq!(load_mcp_servers(), servers);
    std::fs::write(dir.join("mcp-servers.json"), "[oops").unwrap();
    assert_eq!(load_mcp_servers(), servers);
    let kept = std::fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().path()).find(|path| path.to_string_lossy().contains("mcp-servers.damaged-"));
    assert_eq!(std::fs::read_to_string(kept.unwrap()).unwrap(), "[oops");
    // SAFETY: as above.
    unsafe { std::env::remove_var("REQ_STUDIO_DATA_DIR") };
    let _ = std::fs::remove_dir_all(dir);
}
