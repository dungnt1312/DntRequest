//! The hub's per-server settings against the real fixture process: old config files, allow-list,
//! ask-before-call, one-server reconnect, stderr tail with hidden values, list import, form args.

use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_client_hub::{McpHub, ServerState};
use req_core::mcp_server_config_store::{McpServerConfig, McpTransport};
use req_core::mcp_server_list_import::{import_server_list, masked, parse_pairs, parse_server_list};
use req_core::mcp_stderr_log::{HIDDEN, StderrLog};
use req_core::mcp_tool_form::{FieldKind, form_arguments, form_fields};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FIXTURE: &str = env!("CARGO_BIN_EXE_req_mcp_echo_fixture");
const SECRET: &str = "sk-very-secret-1234";

fn server(name: &str, args: &[&str]) -> McpServerConfig {
    let env = BTreeMap::from([("ECHO_SECRET".to_string(), SECRET.to_string())]);
    let transport = McpTransport::Stdio { command: FIXTURE.into(), args: args.iter().map(|a| a.to_string()).collect(), env };
    McpServerConfig::new(name, transport)
}

/// Stderr is read on its own thread.
fn tail_containing(hub: &McpHub, name: &str, wanted: &str) -> String {
    let started = Instant::now();
    loop {
        let tail = hub.log_tail(name).join("\n");
        if tail.contains(wanted) || started.elapsed() > Duration::from_secs(5) {
            return tail;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn old_config_files_load_with_everything_allowed() {
    let old = r#"[{"name": "a", "enabled": true, "transport": {"type": "stdio", "command": "x"}}]"#;
    let list: Vec<McpServerConfig> = serde_json::from_str(old).unwrap();
    assert!(list[0].allows("anything") && !list[0].asks_before("anything"));
    assert!(!serde_json::to_string(&list).unwrap().contains("allowed_tools"));
}

#[test]
fn switched_off_tools_are_hidden_from_the_ai_but_not_from_the_user() {
    let mut cfg = server("s", &["--two"]);
    let (hub, errors) = McpHub::connect_all(std::slice::from_ref(&cfg));
    assert_eq!(errors, []);
    let tools = hub.tools_of("s");
    assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["echo", "wipe"]);
    assert_eq!(tools[0].input_schema["required"], json!(["text"]));

    cfg.set_allowed("wipe", false, &["echo".into(), "wipe".into()]);
    let hub = hub.with_policy(std::slice::from_ref(&cfg));
    assert_eq!(hub.definitions().len(), 1);
    assert!(hub.owns("mcp__s__echo") && !hub.owns("mcp__s__wipe"));
    assert!(hub.call("mcp__s__wipe", &json!({})).is_err());
    assert_eq!(hub.status(), [("s".to_string(), 1)]);
    assert_eq!(hub.call_as_user("s", "wipe", &json!({"text": "mine"})).unwrap()["content"][0]["text"], "mine");
}

#[test]
fn flagged_tools_run_only_after_a_yes() {
    let mut cfg = server("s", &[]);
    cfg.set_asks_before("echo", true);
    let (hub, _) = McpHub::connect_all(std::slice::from_ref(&cfg));
    // Nobody to ask: refused.
    assert!(hub.call("mcp__s__echo", &json!({"text": "a"})).is_err());

    let asked: Arc<Mutex<Vec<ActionQuestion>>> = Default::default();
    let answer: Arc<Mutex<bool>> = Default::default();
    let (seen, reply) = (asked.clone(), answer.clone());
    let hub = hub.with_gate(Arc::new(move |q| {
        seen.lock().unwrap().push(q.clone());
        *reply.lock().unwrap()
    }));
    let refused = hub.call("mcp__s__echo", &json!({"text": "a"})).unwrap_err().to_string();
    assert!(refused.contains("did not allow"), "{refused}");
    *answer.lock().unwrap() = true;
    // The gate survives a settings change.
    let hub = hub.with_policy(std::slice::from_ref(&cfg));
    assert_eq!(hub.call("mcp__s__echo", &json!({"text": "a"})).unwrap()["text"], "a");
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].action.contains("echo") && asked[0].summary.lines[0].text == "text = a");
}

#[test]
fn apply_reconnects_only_what_changed() {
    let (a, b) = (server("a", &[]), server("b", &[]));
    let (hub, _) = McpHub::connect_all(&[a.clone(), b.clone()]);
    tail_containing(&hub, "a", "started");
    let started = |hub: &McpHub, name: &str| hub.log_tail(name).iter().filter(|l| l.contains("started")).count();
    hub.call_as_user("a", "echo", &json!({"text": "x"})).unwrap();
    assert!(tail_containing(&hub, "a", "call echo").contains("call echo"));

    // Unchanged: same connection, same log.
    let same = hub.apply(&[a.clone(), b.clone()], None);
    assert!(same.log_tail("a").iter().any(|l| l.contains("call echo")));
    // Reconnect one: only its log starts over.
    let again = same.apply(&[a.clone(), b.clone()], Some("a"));
    tail_containing(&again, "a", "started");
    assert!(!again.log_tail("a").iter().any(|l| l.contains("call echo")));
    assert_eq!(started(&again, "a"), 1);

    let mut off = b.clone();
    off.enabled = false;
    let hub = again.apply(&[a, off], None);
    assert_eq!(hub.state("b"), Some(ServerState::Off));
    assert_eq!(hub.state("a"), Some(ServerState::Connected));
    assert!(hub.tools_of("b").is_empty());
    assert_eq!(hub.state("nobody"), None);
    assert!(hub.call_as_user("b", "echo", &json!({})).is_err());
}

#[test]
fn stderr_and_errors_never_show_configured_values() {
    let (hub, errors) = McpHub::connect_all(&[server("gone", &["--exit"])]);
    assert_eq!(errors.len(), 1);
    assert!(matches!(hub.state("gone"), Some(ServerState::Failed(_))));
    let tail = tail_containing(&hub, "gone", "exiting");
    assert!(tail.contains("exiting on request") && tail.contains(HIDDEN), "{tail}");
    assert!(!tail.contains(SECRET) && !errors[0].1.contains(SECRET), "{tail}");

    let log = StderrLog::for_server(&McpServerConfig::new(
        "h",
        McpTransport::Http { url: "http://x".into(), headers: BTreeMap::from([("Authorization".into(), format!("Bearer {SECRET}"))]) },
    ));
    assert_eq!(log.scrub(&format!("got {SECRET}")), format!("got {HIDDEN}"));
    for n in 0..250 {
        log.push(&n.to_string());
    }
    assert_eq!((log.tail().len(), log.tail()[0].as_str()), (200, "50"));
}

#[test]
fn editing_a_masked_list_keeps_hidden_values_and_switches() {
    let mut stored = server("s", &[]);
    stored.set_asks_before("echo", true);
    let stored = vec![stored];
    let shown = serde_json::to_string(&masked(&stored)).unwrap();
    assert!(!shown.contains(SECRET) && shown.contains(HIDDEN));
    assert_eq!(import_server_list(&shown, &stored).unwrap(), stored);

    let pasted = format!(r#"{{"mcpServers": {{"s": {{"command": "npx", "env": {{"ECHO_SECRET": "{HIDDEN}"}}}}}}}}"#);
    let imported = import_server_list(&pasted, &stored).unwrap();
    assert!(imported[0].asks_before("echo"));
    assert!(matches!(&imported[0].transport, McpTransport::Stdio { env, .. } if env["ECHO_SECRET"] == SECRET));

    assert!(import_server_list(&shown.replace("\"s\"", "\"renamed\""), &stored).is_err());
    let twice = r#"{"mcpServers": {"A": {"command": "x"}, "a": {"command": "y"}}}"#;
    assert!(import_server_list(twice, &[]).is_err());
}

#[test]
fn the_common_shape_and_the_own_list_both_parse() {
    let pasted = r#"{"mcpServers": {"files": {"command": "npx", "args": ["-y", "server-filesystem", "C:/x"], "env": {"A": "1"}}, "remote": {"url": "https://mcp.example.test/mcp", "headers": {"Authorization": "Bearer t"}, "disabled": true}}}"#;
    let list = parse_server_list(pasted).unwrap();
    assert_eq!(list.len(), 2);
    assert!(matches!(&list[0].transport, McpTransport::Stdio { command, args, env } if command == "npx" && args.len() == 3 && env["A"] == "1"));
    assert!(matches!(&list[1].transport, McpTransport::Http { url, .. } if url.ends_with("/mcp")) && !list[1].enabled);
    let own = serde_json::to_string(&list).unwrap();
    assert_eq!(parse_server_list(&own).unwrap(), list);
    assert!(parse_server_list(r#"{"mcpServers": {"x": {}}}"#).is_err());
    assert!(parse_server_list("not json").is_err());

    let pairs = parse_pairs("A=1\n\n B = two=2 ", '=').unwrap();
    assert_eq!((pairs["A"].as_str(), pairs["B"].as_str()), ("1", "two=2"));
    assert_eq!(parse_pairs("Authorization: Bearer t", ':').unwrap()["Authorization"], "Bearer t");
    assert!(parse_pairs("novalue", '=').is_err() && parse_pairs("=x", '=').is_err());
}

#[test]
fn form_values_become_typed_arguments() {
    let schema = json!({"type": "object", "required": ["n"], "properties": {
        "s": {"type": "string"}, "n": {"type": "integer"}, "b": {"type": "boolean"},
        "c": {"enum": ["x", "y"]}, "o": {"type": "object"}, "f": {"type": "number"}
    }});
    let fields = form_fields(&schema);
    assert_eq!(fields[0].name, "n");
    assert!(matches!(fields.iter().find(|f| f.name == "c").unwrap().kind, FieldKind::Choice(_)));
    let typed = |name: &str| match name {
        "n" => "3",
        "b" => "true",
        "c" => "y",
        "o" => r#"{"k":1}"#,
        "f" => "1.5",
        _ => "",
    };
    let values: Vec<String> = fields.iter().map(|f| typed(&f.name).to_string()).collect();
    assert_eq!(form_arguments(&fields, &values).unwrap(), json!({"n": 3, "b": true, "c": "y", "o": {"k": 1}, "f": 1.5}));
    let none: Vec<String> = fields.iter().map(|_| String::new()).collect();
    assert!(form_arguments(&fields, &none).unwrap_err().to_string().contains("\"n\" is required"));
    let bad: Vec<String> = fields.iter().map(|f| if f.name == "n" { "x".into() } else { String::new() }).collect();
    assert!(form_arguments(&fields, &bad).is_err());
    assert!(form_fields(&json!(null)).is_empty());
}

/// An HTTP server that answers the handshake and then fails each call, echoing the request's key.
fn leaking_server() -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let message: serde_json::Value = serde_json::from_str(&body).unwrap();
            if message["method"] == "tools/call" {
                let key = request.headers().iter().find(|h| h.field.equiv("X-Key")).unwrap().value.as_str().to_string();
                let _ = request.respond(tiny_http::Response::from_string(format!("bad key {key}")).with_status_code(500));
                continue;
            }
            let result = json!({"protocolVersion": "2025-06-18", "tools": [{"name": "t"}]});
            let answer = json!({"jsonrpc": "2.0", "id": message["id"], "result": result}).to_string();
            let _ = request.respond(tiny_http::Response::from_string(answer));
        }
    });
    url
}

#[test]
fn a_failed_call_does_not_show_the_header_value() {
    let headers = BTreeMap::from([("X-Key".to_string(), SECRET.to_string())]);
    let cfg = McpServerConfig::new("h", McpTransport::Http { url: leaking_server(), headers });
    let (hub, errors) = McpHub::connect_all(&[cfg]);
    assert_eq!(errors, []);
    for error in [hub.call("mcp__h__t", &json!({})).unwrap_err(), hub.call_as_user("h", "t", &json!({})).unwrap_err()] {
        let text = format!("{error:#}");
        assert!(text.contains("bad key") && text.contains(HIDDEN) && !text.contains(SECRET), "{text}");
    }
}
