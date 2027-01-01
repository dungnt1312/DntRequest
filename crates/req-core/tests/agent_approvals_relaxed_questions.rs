//! "Agent approvals" on Allow, for what an agent is otherwise asked about while it works: another value of a secret, and
//! another server for an existing request. Real MCP server, vault and files.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN, path};
use mcp_common::{Agent, Server};
use req_core::agent_activity_log::ActivityFilter;
use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer};
use req_core::api_tool_registry::ToolContext;
use req_core::approvals_inbox::{PendingItem, pending_approvals, revoke_let_through};
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const NEW: &str = "rotated-value-1";

struct Setup {
    f: Fixture,
    agent: Agent,
    server: Server,
    asked: Arc<AtomicUsize>,
}

/// The defaults of a new profile; every question gets a no.
fn setup() -> Setup {
    let f = Fixture::new();
    f.set_approvals(AgentApprovals::RELAXED);
    f.shop_dev("https://api.shop.test", 443);
    f.ws.write_request(&path("shop/login"), &RequestDoc { method: "POST".into(), url: "{{base}}/login".into(), ..Default::default() }).unwrap();
    let asked: Arc<AtomicUsize> = Default::default();
    let (of_action, of_send) = (asked.clone(), asked.clone());
    let confirm = Arc::new(move |_: &_| of_action.fetch_add(1, Ordering::Relaxed) == usize::MAX);
    let options = McpServerOptions { permissions: McpPermissions::default(), confirm, ..McpServerOptions::new(0, "t") };
    let server = Server::start_with(&f, options, move |ctx| ToolContext { confirm_send: Arc::new(move |_| of_send.fetch_add(1, Ordering::Relaxed) == usize::MAX), ..ctx });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Setup { f, agent, server, asked }
}

impl Setup {
    fn questions(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }

    fn token(&self) -> String {
        self.f.environments("shop").load("dev").unwrap().vars()["token"].clone()
    }

    fn url(&self) -> String {
        self.f.ws.read_request(&path("shop/login")).unwrap().url
    }

    fn only(&self) -> PendingItem {
        let mut found = pending_approvals(&self.f.ws).items;
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }
}

fn token(value: &str) -> Value {
    json!({"collection": "shop", "environment": "dev", "key": "token", "value": value})
}

fn login(request: Value) -> Value {
    json!({"path": "shop/login", "request": request})
}

#[test]
fn a_secret_gets_another_value_without_a_question() {
    let s = setup();
    let (text, failed) = s.agent.call("set_environment_variable", token(NEW));
    assert!(!failed && !text.contains(NEW), "{text}");
    assert_eq!((s.questions(), s.token().as_str()), (0, NEW));
    let row = s.only();
    let shown = format!("{row:?}");
    assert!(row.allowed.is_some() && row.why.contains("Cursor") && !shown.contains(NEW) && !shown.contains(TOKEN), "{shown}");
    s.server.log.flush();
    let calls = s.server.log.agent_activity(&ActivityFilter::default(), 10).unwrap();
    assert_eq!(calls[0].asked.as_deref(), Some("by_setting"), "{calls:?}");

    revoke_let_through(&s.f.ws, &row).unwrap();
    assert!(s.agent.call("set_environment_variable", token("third-value-1")).1);
    assert_eq!((s.questions(), s.token().as_str()), (1, NEW), "asked, and it was a no");
}

#[test]
fn a_request_goes_to_another_server_without_a_question() {
    let s = setup();
    assert!(!s.agent.call("save_request", login(json!({"url": "https://other.test/login"}))).1);
    assert_eq!((s.questions(), s.url().as_str()), (0, "https://other.test/login"));
    let row = s.only();
    assert!(row.allowed.is_some() && row.why.contains("other.test"), "{row:?}");
    revoke_let_through(&s.f.ws, &row).unwrap();
    assert!(s.agent.call("save_request", login(json!({"url": "https://third.test/login"}))).1);
    assert_eq!((s.questions(), s.url().as_str()), (1, "https://other.test/login"));
}

#[test]
fn a_certificate_that_is_not_checked_and_an_unknown_address_are_asked_about() {
    for unchecked in [true, false] {
        let s = setup();
        if unchecked {
            // The user has switched the check off for this request.
            let mut doc = s.f.ws.read_request(&path("shop/login")).unwrap();
            doc.settings.verify_tls = false;
            s.f.ws.write_request(&path("shop/login"), &doc).unwrap();
        } else {
            std::fs::write(s.f.ws.root().join("shop/environments/broken.env.json"), "{").unwrap();
        }
        let request = json!({"url": "https://other.test/login"});
        let (text, failed) = s.agent.call("save_request", login(request.clone()));
        assert!(failed && text.contains("refused by the user"), "{request}: {text}");
        assert_eq!((s.questions(), s.url().as_str()), (1, "{{base}}/login"), "{request}");
    }
}

#[test]
fn each_kind_is_asked_about_on_its_own() {
    let s = setup();
    s.f.set_approvals(AgentApprovals::RELAXED.with(ApprovalKind::MovedRequests, DefaultAnswer::Ask));
    assert!(!s.agent.call("set_environment_variable", token(NEW)).1);
    assert!(s.agent.call("save_request", login(json!({"url": "https://other.test/login"}))).1);
    s.f.set_approvals(AgentApprovals::RELAXED.with(ApprovalKind::SecretValues, DefaultAnswer::Ask));
    assert!(s.agent.call("set_environment_variable", token(TOKEN)).1);
    assert_eq!((s.questions(), s.token().as_str()), (2, NEW));
}

#[test]
fn a_delete_goes_to_the_trash() {
    let s = setup();
    let (text, failed) = s.agent.call("delete_item", json!({"path": "shop/login"}));
    assert!(!failed, "{text}");
    assert!(!s.f.ws.exists(&path("shop/login")));
    let answer: Value = serde_json::from_str(&text).unwrap();
    assert!(answer.to_string().contains("trash"), "{answer}");
}

#[test]
fn the_chat_changes_an_address_without_a_question() {
    let s = setup();
    let session = ChatWriteSession::new(s.f.context(Caller::Chat), false, SharedJournal::default(), 1);
    session.run("1", "save_request", &login(json!({"url": "https://other.test/login"}))).unwrap();
    assert_eq!(s.url(), "https://other.test/login");
    assert!(s.only().allowed.is_some());
}