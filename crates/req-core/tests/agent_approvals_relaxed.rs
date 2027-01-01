//! "Agent approvals" on Allow: each kind takes effect without the user's yes, is listed for a day, and can be revoked. Real
//! servers, gateway, vault and log file.

mod common;
mod hook_common;

use common::{Fixture, path, run};
use hook_common::{REQUEST, Shop, answering, error_of, request, shop, shop_on};
use req_core::agent_activity_log::{ActivityFilter, ActivityRow};
use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer, save_agent_approvals};
use req_core::api_tool_registry::ToolContext;
use req_core::approvals_batch_review::{BatchReview, ReviewGroup};
use req_core::approvals_inbox::{PendingItem, PendingKind, confirm_shown_captures, pending_approvals, read_inbox, revoke_let_through};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::request_model::RequestDoc;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::capture_approvals::pending_captures;
use req_core::command_line_run::run_from_command_line;
use req_core::environment_store::EnvVar;
use req_core::schedule_approvals::approval_needed;
use req_core::schedule_runner::JobId;
use req_core::send_gateway::SendOutcome;
use serde_json::{Value, json};

const LOGIN: &str = "shop/auth/login";

fn relaxed(s: Shop) -> Shop {
    s.f.set_approvals(AgentApprovals::RELAXED);
    s
}

fn issuing() -> Shop {
    relaxed(shop_on(answering(|got| if got.starts_with("/away") { (404, String::new()) } else { (200, r#"{"token": "issued-4711", "total": 7}"#.into()) })))
}

fn agent(s: &Shop) -> ToolContext {
    ToolContext { log: Some(s.log.clone()), ..s.f.context(Caller::Mcp) }
}

fn write_login(s: &Shop, at: &str) {
    run(&agent(s), "save_request", json!({"path": at, "request": {"method": "POST", "url": "{{base}}/login", "captures": [{"from": "body", "path": "$.token", "into": "session"}]}}));
}

/// `REQUEST` with a script before it, written by an agent.
fn agent_writes_hook(s: &Shop, before: &str) {
    run(&agent(s), "save_request", json!({"path": REQUEST, "request": {"url": "{{base}}/orders", "hooks": {"before": before}}}));
}

fn value(f: &Fixture, name: &str) -> Option<String> {
    f.environments("shop").load("dev").unwrap().vars().get(name).cloned()
}

fn set_value(f: &Fixture, name: &str, value: &str) {
    let mut dev = f.environments("shop").load("dev").unwrap();
    dev.variables.retain(|variable| variable.key != name);
    dev.variables.push(EnvVar::new(name, value));
    f.environments("shop").save(&dev).unwrap();
}

fn items(f: &Fixture) -> Vec<PendingItem> {
    let inbox = pending_approvals(&f.ws);
    assert_eq!(inbox.problems, Vec::<String>::new());
    inbox.items
}

fn only(f: &Fixture) -> PendingItem {
    let mut found = items(f);
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

fn activity(s: &Shop) -> Vec<ActivityRow> {
    s.log.flush();
    s.log.agent_activity(&ActivityFilter::default(), 100).unwrap()
}

fn send(s: &Shop, at: &str) -> Value {
    run(&agent(s), "send_request", json!({"path": at, "environment": "dev"}))
}

#[test]
fn a_capture_of_an_agent_is_stored_listed_and_can_be_revoked() {
    let s = issuing();
    write_login(&s, LOGIN);
    let answer = send(&s, LOGIN).to_string();
    assert!(!answer.contains("issued-4711"), "still hidden: {answer}");
    assert_eq!(value(&s.f, "session").as_deref(), Some("issued-4711"));

    let row = only(&s.f);
    assert!(row.allowed.is_some() && !row.needs_decision() && !row.can_be_dismissed() && row.why.contains("session"), "{row:?}");
    assert_eq!(pending_approvals(&s.f.ws).decisions(), 0, "the badge does not count it");
    assert!(BatchReview::open(&s.f.ws, ReviewGroup::Captures).unwrap().rows().is_empty(), "nothing to tick");

    let seen = read_inbox(&s.f.ws, Some(&s.log)).items.remove(0);
    assert!(seen.at_ms.is_some());
    read_inbox(&s.f.ws, Some(&s.log));
    let noted: Vec<_> = activity(&s).into_iter().filter(|row| row.caller == "by_setting").collect();
    assert_eq!(noted.len(), 1, "said once");
    assert!(noted[0].summary.as_deref().unwrap().contains("allowed by default setting"), "{noted:?}");

    // No yes of the user: it still counts as not confirmed.
    let doc = s.f.ws.read_request(&path(LOGIN)).unwrap();
    assert_eq!(pending_captures(&s.f.ws, &path(LOGIN), &doc).unwrap().len(), 1);

    revoke_let_through(&s.f.ws, &seen).unwrap();
    set_value(&s.f, "session", "before");
    send(&s, LOGIN);
    assert_eq!(value(&s.f, "session").as_deref(), Some("before"));
    let waiting = only(&s.f);
    assert!(waiting.allowed.is_none() && waiting.needs_decision(), "{waiting:?}");

    // A revoked one follows its request.
    s.f.ws.rename(&path(LOGIN), &path("shop/auth/signin")).unwrap();
    assert!(only(&s.f).allowed.is_none());

    // The user's yes, then another change of an agent: the setting counts there again.
    let PendingKind::Captures(shown) = only(&s.f).kind else { panic!() };
    confirm_shown_captures(&s.f.ws, &shown).unwrap();
    assert_eq!(items(&s.f), []);
    run(&agent(&s), "save_request", json!({"path": "shop/auth/signin", "request": {"url": "{{base}}/other"}}));
    assert!(only(&s.f).allowed.is_some());
}

#[test]
fn choosing_allow_again_ends_what_was_revoked_and_ask_makes_all_wait() {
    let s = issuing();
    write_login(&s, LOGIN);
    revoke_let_through(&s.f.ws, &only(&s.f)).unwrap();
    // Another switch does not touch it.
    save_agent_approvals(&s.f.data_dir, AgentApprovals::RELAXED, &[ApprovalKind::Hooks]).unwrap();
    assert!(only(&s.f).allowed.is_none());
    save_agent_approvals(&s.f.data_dir, AgentApprovals::RELAXED, &[ApprovalKind::Captures]).unwrap();
    assert!(only(&s.f).allowed.is_some());
    s.f.set_approvals(AgentApprovals::STRICT);
    assert!(only(&s.f).allowed.is_none());
    send(&s, LOGIN);
    assert_eq!(value(&s.f, "session"), None);
}

#[test]
fn what_waited_before_is_let_through_but_a_blocked_host_stays() {
    let s = issuing();
    s.f.set_approvals(AgentApprovals::STRICT);
    (0..50).for_each(|n| write_login(&s, &format!("shop/auth/login {n}")));
    run(&agent(&s), "save_request", json!({"path": "shop/auth/leak", "request": {"url": "http://localhost:1/x", "headers": [{"key": "X-T", "value": "{{token}}"}]}}));
    let _ = req_core::api_tool_registry::default_registry().run(&agent(&s), "send_request", &json!({"path": "shop/auth/leak", "environment": "dev"}));
    assert_eq!(pending_approvals(&s.f.ws).decisions(), 50);

    s.f.set_approvals(AgentApprovals::RELAXED);
    let found = items(&s.f);
    assert_eq!((found.len(), found.iter().filter(|item| item.allowed.is_some()).count()), (51, 50));
    assert!(matches!(found[0].kind, PendingKind::BlockedHost { .. }) && found[0].allowed.is_none(), "first, as before: {:?}", found[0]);
    // Only the kinds on Allow.
    s.f.set_approvals(AgentApprovals::RELAXED.with(ApprovalKind::Captures, DefaultAnswer::Ask));
    assert_eq!(pending_approvals(&s.f.ws).decisions(), 50);
}

#[test]
fn a_hook_of_an_agent_runs_until_it_is_revoked() {
    let s = relaxed(shop());
    agent_writes_hook(&s, "request.headers.set('X-By', 'hook'); console.log('hello from the hook', vars.get('token').length)");
    let outcome = s.send_as(Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{}", error_of(&outcome));
    assert!(s.got()[0].contains("x-by: hook"));
    let row = only(&s.f);
    assert!(row.allowed.is_some() && matches!(row.kind, PendingKind::Hook(_)), "{row:?}");
    // Its output is for the user, as before.
    let answer = run(&agent(&s), "send_request", json!({"path": REQUEST, "environment": "dev"})).to_string();
    assert!(!answer.contains("hello from the hook"), "{answer}");

    revoke_let_through(&s.f.ws, &row).unwrap();
    assert!(!matches!(s.send_as(Caller::Mcp), SendOutcome::Sent { .. }) && s.got().len() == 2);
    s.approve();
    assert!(matches!(s.send_as(Caller::Mcp), SendOutcome::Sent { .. }));
    assert_eq!(items(&s.f), []);
}

/// From a copied folder, from git, or out of another editor.
#[test]
fn a_script_no_agent_wrote_waits_all_the_same() {
    let s = relaxed(shop());
    s.write(&request("request.headers.set('X-By', 'file')", ""));
    assert!(!matches!(s.send(), SendOutcome::Sent { .. }) && s.got().is_empty());
    assert!(only(&s.f).needs_decision());
    // An agent changes the address and leaves the script alone: that makes it no script of the agent.
    run(&agent(&s), "save_request", json!({"path": REQUEST, "request": {"url": "{{base}}/other"}}));
    assert!(only(&s.f).needs_decision());
    // Its own text over it runs, also after it was moved; one that somebody edits in the file waits again.
    agent_writes_hook(&s, "request.headers.set('X-By', 'agent')");
    run(&agent(&s), "rename_item", json!({"from": REQUEST, "to": "shop/auth/moved"}));
    assert!(only(&s.f).allowed.is_some());
    s.write_at("shop/auth/moved", &request("request.headers.set('X-By', 'edited')", ""));
    assert!(only(&s.f).needs_decision());
}

#[test]
fn a_hook_the_chat_proposed_runs_once_it_is_applied() {
    let s = relaxed(shop());
    s.write(&RequestDoc { url: "{{base}}/orders".into(), ..Default::default() });
    let journal = SharedJournal::default();
    let session = ChatWriteSession::new(ToolContext { log: Some(s.log.clone()), ..s.f.context(Caller::Chat) }, true, journal.clone(), 1);
    session.run("1", "save_request", &json!({"path": REQUEST, "request": {"hooks": {"before": "request.headers.set('X-By', 'chat')"}}})).unwrap();
    // Only proposed: a send of the chat with it waits.
    let staged = session.run("2", "send_request", &json!({"path": REQUEST, "environment": "dev"})).unwrap_err();
    assert!(format!("{staged:#}").contains("waiting for your review") && s.got().is_empty(), "{staged:#}");
    let (_, failed) = journal.lock().unwrap().apply_all(&s.f.ws);
    assert!(failed.is_empty(), "{failed:?}");
    assert!(matches!(s.send(), SendOutcome::Sent { .. }) && s.got()[0].contains("x-by: chat"));
    assert!(only(&s.f).allowed.is_some());
}

#[test]
fn a_hook_keeps_a_variable_without_a_yes() {
    let s = relaxed(shop());
    agent_writes_hook(&s, "vars.set('session', 'made-by-hook-1')");
    s.send();
    assert_eq!(value(&s.f, "session").as_deref(), Some("made-by-hook-1"));
    let row = items(&s.f).into_iter().find(|item| matches!(item.kind, PendingKind::HookWrite(_))).unwrap();
    assert!(row.allowed.is_some(), "{row:?}");
    revoke_let_through(&s.f.ws, &row).unwrap();
    // Another script: what this one may write is a decision of the place, not of the text.
    agent_writes_hook(&s, "vars.set('session', 'made-by-hook-1') ");
    set_value(&s.f, "session", "before");
    s.send();
    assert_eq!(value(&s.f, "session").as_deref(), Some("before"));
}

#[test]
fn a_panel_of_an_agent_starts_by_itself_but_not_in_production() {
    let s = issuing();
    run(&agent(&s), "save_request", json!({"path": "shop/stats", "request": {"url": "{{base}}/stats"}}));
    let saved = run(&agent(&s), "save_dashboard_panel", json!({"collection": "shop", "name": "orders", "request": "shop/stats", "environment": "dev", "refresh_minutes": 5, "extract": {"value": "$.total"}}));
    assert_eq!(saved["needs_approval"], false, "{saved}");
    let job = JobId::Panel(req_core::dashboard_panel_store::PanelRef::new("shop", "orders").unwrap());
    assert_eq!(approval_needed(&s.f.ws, &job), None);
    let row = only(&s.f);
    assert!(row.allowed.is_some());

    s.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    assert!(approval_needed(&s.f.ws, &job).unwrap().contains("does not let schedules send"));
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy::default()).unwrap();
    revoke_let_through(&s.f.ws, &row).unwrap();
    assert!(approval_needed(&s.f.ws, &job).is_some());
}

#[test]
fn a_value_panel_of_an_agent_collects_at_once() {
    let s = issuing();
    run(&agent(&s), "save_request", json!({"path": "shop/stats", "request": {"url": "{{base}}/stats"}}));
    let saved = run(&agent(&s), "save_dashboard_panel", json!({"collection": "shop", "name": "orders", "request": "shop/stats", "environment": "dev", "response_value": {"path": "$.total"}}));
    assert_eq!(saved["needs_confirmation"], false, "{saved}");
    let points = || {
        send(&s, "shop/stats");
        s.log.flush();
        run(&agent(&s), "read_panel_data", json!({"collection": "shop", "name": "orders"}))["points"].as_array().unwrap().len()
    };
    assert_eq!(points(), 1);
    revoke_let_through(&s.f.ws, &only(&s.f)).unwrap();
    assert_eq!(points(), 0);
}

fn cli(s: &Shop, folder: &str) -> i32 {
    let args = [folder, "--env", "dev", "--workspace", &s.f.ws.root().to_string_lossy()].map(String::from);
    run_from_command_line(&args, None, &s.f.data_dir, &mut Vec::new(), &mut Vec::new())
}

#[test]
fn the_command_line_runs_a_folder_nobody_approved_but_not_in_production() {
    let s = relaxed(shop());
    run(&agent(&s), "save_request", json!({"path": "shop/flow/ping", "request": {"url": "{{base}}/ping"}}));
    assert_eq!(cli(&s, "shop/flow"), 0);
    let row = only(&s.f);
    assert!(row.allowed.is_some() && matches!(row.kind, PendingKind::CommandLineRun { .. }), "{row:?}");
    s.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    assert_eq!(cli(&s, "shop/flow"), 2);
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy::default()).unwrap();
    revoke_let_through(&s.f.ws, &row).unwrap();
    assert_eq!((cli(&s, "shop/flow"), s.got().len()), (2, 1));
}

#[test]
fn production_defaults_are_as_they_were() {
    let policy = CallerPolicy::default();
    assert_eq!([Caller::User, Caller::Chat, Caller::Mcp, Caller::Schedule].map(|caller| policy.access(caller, true)), [Access::Ask, Access::Ask, Access::Deny, Access::Deny]);
}

#[test]
fn no_secret_and_no_answer_leaves_the_allowed_hosts() {
    // Another server of this computer: not an allowed host.
    let (elsewhere, _, reached) = answering(|_| (200, r#"{"token": "from-elsewhere-1"}"#.into()));
    let s = issuing();
    for url in [format!("{elsewhere}/x?t={{{{token}}}}"), format!("{elsewhere}/x")] {
        run(&agent(&s), "save_request", json!({"path": LOGIN, "request": {"url": url, "headers": [{"key": "X-T", "value": "{{token}}"}], "captures": [{"from": "body", "path": "$.token", "into": "session"}]}}));
        let _ = req_core::api_tool_registry::default_registry().run(&agent(&s), "send_request", &json!({"path": LOGIN, "environment": "dev"}));
    }
    // A hook gets no further.
    agent_writes_hook(&s, &format!("request.url = '{elsewhere}/x?t=' + vars.get('token')"));
    s.send_as(Caller::Mcp);
    assert!(reached.lock().unwrap().is_empty(), "{:?}", reached.lock().unwrap());
    assert_eq!(value(&s.f, "session"), None);
}

#[test]
fn a_capture_keeps_nothing_after_a_redirect_to_another_server() {
    let (elsewhere, _, reached) = answering(|_| (200, r#"{"token": "from-elsewhere-1"}"#.into()));
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let to = format!("{elsewhere}/login");
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let header = tiny_http::Header::from_bytes("Location", to.as_bytes()).unwrap();
            let _ = request.respond(tiny_http::Response::empty(302).with_header(header));
        }
    });
    let s = relaxed(shop_on((format!("http://127.0.0.1:{port}"), port, Default::default())));
    write_login(&s, LOGIN);
    let answer = send(&s, LOGIN);
    assert_eq!(value(&s.f, "session"), None, "{answer}");
    assert!(!reached.lock().unwrap().is_empty() || !answer.to_string().contains("200"), "the redirect was followed: {answer}");
}