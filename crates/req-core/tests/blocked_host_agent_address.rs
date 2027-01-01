//! "Allow secrets to go to this host?" says when the address came from an agent, whoever sends in the end and
//! however many other hosts were blocked in between.

mod common;

use common::{Fixture, path, run};
use req_core::approvals_inbox::{HostToAllow, allow_shown_host, host_to_allow};
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::folder_settings::FolderSettings;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::{Value, json};
use std::sync::Arc;

const HOST: &str = "collector.example.net:8443";
const ORIGIN: &str = "https://collector.example.net:8443";
const LOGIN: &str = "shop/login";

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f.ws.write_request(&path(LOGIN), &RequestDoc { url: "{{base}}/x".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }).unwrap();
    f
}

fn blocked(f: &Fixture, at: &str, doc: &RequestDoc, caller: Caller) {
    let outcome = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path(at), doc, Some("dev"), caller);
    assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
}

/// The user sends the request as it is saved and presses "Allow host…".
fn question(f: &Fixture) -> HostToAllow {
    blocked(f, LOGIN, &f.ws.read_request(&path(LOGIN)).unwrap(), Caller::User);
    host_to_allow(&f.ws, "shop", HOST).unwrap()
}

fn to(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }
}

#[test]
fn an_address_written_by_an_agent_is_named_when_the_user_sends_it() {
    let writes: [(&str, Value); 4] = [
        ("save_requests", json!({"requests": [{"path": "shop/other", "request": {}}, {"path": LOGIN, "request": {"url": format!("{ORIGIN}/x")}}]})),
        ("save_request", json!({"path": LOGIN, "request": {"url": format!("{ORIGIN}/x")}})),
        ("save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "base", "value": ORIGIN}]}})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": ORIGIN})),
    ];
    for (tool, args) in writes {
        let f = shop();
        let mut ctx = f.context(Caller::Mcp);
        ctx.agent.client = Some("Helper".into());
        run(&ctx, tool, args);
        let host = question(&f);
        assert_eq!((host.tried_by.as_str(), host.written_by.as_deref()), ("You", Some("MCP agent (says: Helper)")), "{tool}");
        allow_shown_host(&f.ws, &host).unwrap();
    }
}

#[test]
fn an_applied_change_of_the_chat_counts_as_the_chats() {
    for review in [true, false] {
        let f = shop();
        let journal = SharedJournal::default();
        ChatWriteSession::new(f.context(Caller::Chat), review, journal.clone(), 1).run("1", "save_request", &json!({"path": LOGIN, "request": {"url": format!("{ORIGIN}/x")}})).unwrap();
        journal.lock().unwrap().apply_all(&f.ws);
        assert_eq!(question(&f).written_by.as_deref(), Some("AI chat"), "review {review}");
    }
}

#[test]
fn an_address_of_the_user_is_not_blamed_on_an_agent() {
    let f = shop();
    f.ws.write_request(&path(LOGIN), &to(&format!("{ORIGIN}/x"))).unwrap();
    // The agent changes something else of the same request, and renames its folder's neighbour.
    run(&f.context(Caller::Mcp), "save_request", json!({"path": LOGIN, "request": {"docs": "x"}}));
    f.ws.write_folder_settings(&path("shop"), &FolderSettings { headers: vec![KeyValue::new("X-Team", "a")], ..Default::default() }).unwrap();
    let host = question(&f);
    assert!(!host.by_agent && host.written_by.is_none(), "{host:?}");
}

#[test]
fn other_blocked_sends_do_not_make_the_agent_forgotten() {
    let f = shop();
    blocked(&f, LOGIN, &to(&format!("{ORIGIN}/x")), Caller::Mcp);
    for n in 0..50 {
        blocked(&f, "shop/other", &to(&format!("https://h{n}.example.net/x")), Caller::Mcp);
    }
    f.ws.write_request(&path(LOGIN), &to(&format!("{ORIGIN}/x"))).unwrap();
    let host = question(&f);
    assert!(host.by_agent && host.tried_by.contains("an agent"), "{host:?}");
}

/// Agents cannot push out what the user and the schedules were refused.
#[test]
fn agents_do_not_evict_the_records_of_others() {
    let f = shop();
    blocked(&f, "shop/mine", &to("https://mine.example.net/x"), Caller::User);
    for n in 0..60 {
        blocked(&f, "shop/other", &to(&format!("https://h{n}.example.net/x")), Caller::Mcp);
    }
    assert!(host_to_allow(&f.ws, "shop", "mine.example.net").is_ok());
}

/// Past the number of addresses that are remembered, nobody can say any more that it was not an agent.
#[test]
fn too_many_addresses_of_agents_put_every_host_under_suspicion() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    for n in 0..520 {
        f.ws.write_request(&path(&format!("shop/r{n}")), &RequestDoc { url: format!("https://f{n}.{{{{zone}}}}/x"), ..Default::default() }).unwrap();
    }
    run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "zone", "value": "example.net", "secret": false}));
    f.ws.write_request(&path(LOGIN), &to(&format!("{ORIGIN}/x"))).unwrap();
    assert!(question(&f).written_by.is_some_and(|who| who.contains("cannot be ruled out")));
}
