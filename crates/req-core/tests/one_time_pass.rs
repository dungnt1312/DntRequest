//! "Allow next time": a question that nobody answered in time, a yes in Approvals, and the same call once more.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN, Seen, echo_server, path};
use mcp_common::{Agent, Server};
use req_core::agent_call_trail::note_timed_out_and_kept;
use req_core::api_tool_registry::ToolContext;
use req_core::approvals_inbox::{PendingItem, PendingKind, ShownRow, allow_next_time, dismiss, note_unanswered_question, pending_approvals};
use req_core::caller_policy::{Access, CallerPolicy};
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::one_time_pass::take_pass;
use req_core::request_model::{RequestBody, RequestDoc};
use req_core::send_gateway::SendQuestion;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct Setup {
    f: Fixture,
    seen: Seen,
    agent: Agent,
    _server: Server,
    /// Questions that were shown; nobody answers one.
    shown: Arc<Mutex<usize>>,
    /// The last one about a send.
    last: Arc<Mutex<Option<SendQuestion>>>,
}

fn shown_rows() -> Vec<ShownRow> {
    vec![ShownRow { label: "Goes to".into(), text: "somewhere".into(), risk: false }]
}

/// The two questions as the app asks them: a yes given before is looked for, and without an answer they are kept.
fn setup(write: Access) -> Setup {
    let f = Fixture::new();
    let (base, port, seen) = echo_server();
    f.shop_dev(&base, port);
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }).unwrap();
    f.ws.write_request(&path("shop/orders"), &orders("one")).unwrap();
    let shown = Arc::new(Mutex::new(0));
    let (ws, count) = (f.ws.clone(), shown.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        if take_pass(&ws, question) {
            return true;
        }
        *count.lock().unwrap() += 1;
        assert!(note_unanswered_question(&ws, question, shown_rows()).unwrap());
        note_timed_out_and_kept();
        false
    });
    let permissions = McpPermissions { write, delete: Access::Allow, ..Default::default() };
    let last: Arc<Mutex<Option<SendQuestion>>> = Default::default();
    let (ws, count, seen_last) = (f.ws.clone(), shown.clone(), last.clone());
    let server = Server::start_with(&f, McpServerOptions { permissions, confirm, ..McpServerOptions::new(0, "t") }, move |ctx| ToolContext {
        confirm_send: Arc::new(move |question| {
            *seen_last.lock().unwrap() = Some(question.clone());
            if take_pass(&ws, question) {
                return true;
            }
            *count.lock().unwrap() += 1;
            assert!(note_unanswered_question(&ws, question, shown_rows()).unwrap());
            note_timed_out_and_kept();
            false
        }),
        ..ctx
    });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Setup { f, seen, agent, _server: server, shown, last }
}

fn orders(text: &str) -> RequestDoc {
    RequestDoc { method: "POST".into(), url: "{{base}}/orders?at={{$uuid}}".into(), body: RequestBody::Raw { content_type: "text/plain".into(), text: text.into() }, ..Default::default() }
}

fn send() -> Value {
    json!({"path": "shop/orders", "environment": "dev"})
}

impl Setup {
    fn rows(&self) -> Vec<PendingItem> {
        pending_approvals(&self.f.ws).items.into_iter().filter(|item| matches!(item.kind, PendingKind::UnansweredQuestion { .. })).collect()
    }

    fn allow(&self) {
        let rows = self.rows();
        assert_eq!(rows.len(), 1, "{rows:?}");
        allow_next_time(&self.f.ws, &rows[0]).unwrap();
        assert!(self.is_allowed());
    }

    fn is_allowed(&self) -> bool {
        self.rows().iter().any(|item| matches!(&item.kind, PendingKind::UnansweredQuestion { question: Some(question), .. } if question.allowed))
    }

    /// Whether the call went through, and how many questions it showed.
    fn call(&self, tool: &str, args: Value) -> (bool, usize) {
        let before = *self.shown.lock().unwrap();
        let (text, failed) = self.agent.call(tool, args);
        let asked = *self.shown.lock().unwrap() - before;
        if failed && asked > 0 {
            assert!(text.contains("nobody answered in time. The user can allow it in the app (Approvals > Allow next time), then repeat exactly the same call"), "{text}");
        }
        (!failed, asked)
    }

    fn sent(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

#[test]
fn the_same_send_passes_once() {
    let s = setup(Access::Allow);
    assert_eq!((s.call("send_request", send()), s.sent()), ((false, 1), 0));
    // Asked again without a yes: still one row.
    assert_eq!((s.call("send_request", send()), s.rows().len()), ((false, 1), 1));
    assert!(!s.is_allowed());
    s.allow();
    assert_eq!((s.call("send_request", send()), s.sent()), ((true, 0), 1));
    assert!(s.rows().is_empty(), "used up");
    assert_eq!((s.call("send_request", send()), s.sent()), ((false, 1), 1));
}

#[test]
fn the_same_write_passes_once_and_not_after_the_item_changed() {
    let s = setup(Access::Ask);
    let args = json!({"path": "shop/orders", "request": {"docs": "read me"}});
    assert_eq!(s.call("save_request", args.clone()), (false, 1));
    s.allow();
    assert_eq!(s.call("save_request", args.clone()), (true, 0));
    assert_eq!(s.call("save_request", args.clone()), (false, 1));
    s.allow();
    s.f.ws.write_request(&path("shop/orders"), &orders("typed by the user since")).unwrap();
    assert_eq!(s.call("save_request", args), (false, 1));
}

#[test]
fn another_call_or_another_request_is_asked_about() {
    let s = setup(Access::Allow);
    s.call("send_request", send());
    s.allow();
    // Another argument, another tool, and the same words with another body of the same length behind them.
    assert_eq!(s.call("send_request", json!({"path": "shop/orders", "environment": "dev", "timeout_seconds": 9})), (false, 1));
    assert_eq!(s.call("run_collection", json!({"path": "shop", "environment": "dev"})), (false, 1));
    s.f.ws.write_request(&path("shop/orders"), &orders("two")).unwrap();
    assert_eq!(s.call("send_request", send()), (false, 1));
    s.f.ws.write_request(&path("shop/orders"), &orders("one")).unwrap();
    // A visible value goes into the request; a new token of the user is no other request.
    let store = s.f.environments("shop");
    store.set_variable("dev", "seen", "a", Some(false)).unwrap();
    assert_eq!(s.call("send_request", send()), (false, 1));
    assert_eq!(s.sent(), 0);
}

#[test]
fn a_new_value_of_a_secret_does_not_end_a_pass() {
    let s = setup(Access::Allow);
    s.call("send_request", send());
    s.allow();
    s.f.environments("shop").set_variable("dev", "token", "rotated-value-1", None).unwrap();
    assert_eq!((s.call("send_request", send()), s.sent()), ((true, 0), 1));
}

#[test]
fn a_run_passes_as_a_whole() {
    let s = setup(Access::Allow);
    let run = json!({"path": "shop", "environment": "dev"});
    assert_eq!(s.call("run_collection", run.clone()), (false, 1));
    s.allow();
    assert_eq!((s.call("run_collection", run), s.sent()), ((true, 0), 1));
}

#[test]
fn what_is_denied_stays_denied_and_dismissing_takes_the_yes_back() {
    let s = setup(Access::Allow);
    s.call("send_request", send());
    s.allow();
    let policy = |access| s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(access), ..Default::default() }).unwrap();
    policy(Access::Deny);
    assert_eq!(s.call("send_request", send()), (false, 0));
    policy(Access::Ask);
    dismiss(&s.f.ws, &s.rows()[0]).unwrap();
    assert_eq!((s.call("send_request", send()), s.sent()), ((false, 1), 0));
}

/// A yes to other values for a secret is one for the value that stood there.
#[test]
fn a_replaced_secret_is_bound_to_its_old_value() {
    let s = setup(Access::Allow);
    let args = json!({"collection": "shop", "environment": "dev", "variables": [{"key": "token", "value": "rotated-value-1"}]});
    assert_eq!(s.call("set_variables", args.clone()), (false, 1));
    assert!(!format!("{:?}", s.rows()).contains("rotated-value-1"));
    s.allow();
    s.f.environments("shop").set_variable("dev", "token", "typed-by-the-user", None).unwrap();
    assert_eq!(s.call("set_variables", args.clone()), (false, 1));
    s.f.environments("shop").set_variable("dev", "token", TOKEN, None).unwrap();
    assert_eq!(s.call("set_variables", args), (true, 0));
    assert_eq!(s.f.environments("shop").load("dev").unwrap().vars()["token"], "rotated-value-1");
}

#[test]
fn a_question_that_cannot_be_kept_as_a_whole_cannot_be_allowed() {
    let s = setup(Access::Allow);
    s.call("send_request", send());
    let rows = s.rows();
    assert!(matches!(&rows[0].kind, PendingKind::UnansweredQuestion { question: Some(question), .. } if question.rows == shown_rows()), "{rows:?}");
    let asked = s.last.lock().unwrap().clone().unwrap();
    let long: Vec<ShownRow> = (0..401).flat_map(|_| shown_rows()).collect();
    for shown in [long, Vec::new()] {
        assert!(!note_unanswered_question(&s.f.ws, &asked, shown).unwrap());
    }
    // One that belongs to no call of a tool.
    assert!(!note_unanswered_question(&s.f.ws, &SendQuestion { fingerprint: String::new(), ..asked }, shown_rows()).unwrap());
    let kept_out: Vec<PendingItem> = s.rows().into_iter().filter(|item| matches!(item.kind, PendingKind::UnansweredQuestion { question: None, .. })).collect();
    assert!(kept_out.len() == 1 && allow_next_time(&s.f.ws, &kept_out[0]).is_err(), "{kept_out:?}");
}
