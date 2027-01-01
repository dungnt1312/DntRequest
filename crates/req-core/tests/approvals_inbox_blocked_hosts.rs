//! A yes to a blocked host is an informed one: an agent can get itself blocked on purpose, so that its
//! host stands in the list. Also: what the badge counts, and what "Dismiss" does to an old approval.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run};
use req_core::approvals_inbox::{HostToAllow, PendingItem, PendingKind, allow_shown_host, dismiss, host_to_allow, note_unanswered_question, pending_approvals};
use req_core::caller_policy::Caller;
use req_core::command_line_run::run_from_command_line;
use req_core::environment_store::{EnvVar, Environment};
use req_core::project_ref::ProjectRef;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::schedule_approvals::approval_needed;
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use req_core::send_gateway::{QuestionPurpose, SendContext, SendOutcome, SendQuestion, send, send_saved};
use serde_json::json;
use std::sync::Arc;

const REQUEST: &str = "shop/flow/login";
const COLLECTOR: &str = "https://collector.example.net:8443/x";

fn shop() -> Fixture {
    let (base, port, _) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f.ws.create_folder(&path("shop/flow")).unwrap();
    f
}

fn doc(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..Default::default() }
}

fn blocked_as(f: &Fixture, at: &str, url: &str, caller: Caller, detail: Option<&str>) {
    let mut context = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    context.caller_detail = detail.map(String::from);
    let outcome = send_saved(&context, &path(at), &doc(url), Some("dev"), caller);
    assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
}

fn blocked(f: &Fixture, url: &str, caller: Caller) {
    blocked_as(f, REQUEST, url, caller, None);
}

fn items(f: &Fixture) -> Vec<PendingItem> {
    let inbox = pending_approvals(&f.ws);
    assert!(inbox.problems.is_empty() && !format!("{inbox:?}").contains(TOKEN), "{inbox:?}");
    inbox.items
}

fn shown(item: &PendingItem) -> HostToAllow {
    let PendingKind::BlockedHost { allow: Some(allow), .. } = &item.kind else { panic!("{item:?}") };
    allow.clone()
}

fn hosts(f: &Fixture) -> Vec<String> {
    f.trusted("shop").allowed_hosts().to_vec()
}

#[test]
fn the_user_reads_who_tried_what_and_which_secrets() {
    let f = shop();
    blocked_as(&f, REQUEST, COLLECTOR, Caller::Mcp, Some("Claude Code"));
    let allow = shown(&items(&f)[0]);
    assert_eq!((allow.entry.as_str(), allow.address.as_str(), allow.host_and_port.as_str()), ("collector.example.net:8443", "https://collector.example.net:8443", "collector.example.net:8443"));
    assert_eq!((allow.collection.as_str(), allow.tried_by.as_str(), allow.request.as_deref()), ("shop", "MCP agent (says: Claude Code)", Some(REQUEST)));
    assert!(allow.by_agent && allow.secrets.as_deref() == Some(&["token".to_string()]), "{allow:?}");
    // The same words on the blocked request itself.
    assert_eq!(host_to_allow(&f.ws, "shop", &allow.entry).unwrap(), allow);

    for (caller, detail, who, by_agent) in [(Caller::User, None, "You", false), (Caller::Chat, None, "AI chat", true), (Caller::Mcp, None, "MCP agent", true), (Caller::Schedule, None, "Schedule", false), (Caller::Schedule, Some("command line"), "Command line", false)] {
        let f = shop();
        blocked_as(&f, REQUEST, COLLECTOR, caller, detail);
        let allow = shown(&items(&f)[0]);
        assert_eq!((allow.tried_by.as_str(), allow.by_agent), (who, by_agent));
    }
}

/// An agent brings the host up, then the user (or a schedule) runs into the same block.
#[test]
fn a_later_try_of_the_user_does_not_hide_the_agent() {
    let f = shop();
    blocked(&f, COLLECTOR, Caller::Chat);
    blocked(&f, COLLECTOR, Caller::User);
    blocked(&f, COLLECTOR, Caller::User);
    let allow = host_to_allow(&f.ws, "shop", "collector.example.net:8443").unwrap();
    assert!(allow.by_agent && allow.tried_by.starts_with("You") && allow.tried_by.contains("agent"), "{allow:?}");
}

#[test]
fn the_address_is_written_out() {
    let f = shop();
    for (url, entry, address, without_tls) in [
        ("https://api.example.test/x", "api.example.test", "https://api.example.test:443", false),
        ("http://plain.example.test/x", "http://plain.example.test", "http://plain.example.test:80", true),
        ("https://[2001:db8::1]:9/x", "[2001:db8::1]:9", "https://[2001:db8::1]:9", false),
        ("http://127.0.0.1:9/x", "127.0.0.1:9", "http(s)://127.0.0.1:9", false),
        // Looks like the host, but is only the user name.
        ("https://api.example.test@other.example.test/x", "other.example.test", "https://other.example.test:443", false),
        // A look-alike letter: shown as what is really asked for.
        ("https://\u{0430}pi.example.test/x", "xn--pi-6kc.example.test", "https://xn--pi-6kc.example.test:443", false),
    ] {
        blocked(&f, url, Caller::Mcp);
        let allow = shown(&items(&f)[0]);
        assert_eq!((allow.entry.as_str(), allow.address.as_str(), allow.without_tls), (entry, address, without_tls));
        allow_shown_host(&f.ws, &allow).unwrap();
        assert_eq!(hosts(&f).last().unwrap(), entry);
    }
}

#[test]
fn a_yes_adds_exactly_the_entry_that_was_shown() {
    let f = shop();
    let before = hosts(&f);
    blocked(&f, COLLECTOR, Caller::Mcp);
    blocked(&f, "https://api.example.test/x", Caller::User);
    let found = items(&f);
    allow_shown_host(&f.ws, &shown(&found[1])).unwrap();
    assert_eq!(hosts(&f), [&before[..], &["collector.example.net:8443".to_string()]].concat());
    assert_eq!(items(&f), found[..1], "its entry is gone, the other one stays");
}

#[test]
fn a_yes_to_something_else_than_what_is_recorded_now_is_refused() {
    let f = shop();
    let before = hosts(&f);
    let refused = |allow: &HostToAllow, what: &str| {
        let error = allow_shown_host(&f.ws, allow).expect_err(what).to_string();
        assert!(error.contains("out of date"), "{what}: {error}");
        assert_eq!(hosts(&f), before, "{what}");
    };
    blocked(&f, COLLECTOR, Caller::User);
    let read = shown(&items(&f)[0]);
    // Again the same: nothing the user read is different.
    blocked(&f, COLLECTOR, Caller::User);
    assert_eq!(shown(&items(&f)[0]), read);
    // An agent tries it while the question is open.
    blocked(&f, COLLECTOR, Caller::Mcp);
    refused(&read, "another caller");
    let read = shown(&items(&f)[0]);
    blocked_as(&f, "shop/flow/other", COLLECTOR, Caller::Mcp, None);
    refused(&read, "another request");
    let read = shown(&items(&f)[0]);
    let variables = [f.environments("shop").load("dev").unwrap().variables, vec![EnvVar::new("password", "pass-1234-word")]].concat();
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let more = RequestDoc { headers: vec![KeyValue::new("X-Key", "{{token}}"), KeyValue::new("X-Pass", "{{password}}")], ..doc(COLLECTOR) };
    send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path("shop/flow/other"), &more, Some("dev"), Caller::Mcp);
    refused(&read, "more secrets");
    let item = items(&f).remove(0);
    for edit in [|allow: &mut HostToAllow| allow.entry = "evil.example.test".into(), |allow: &mut HostToAllow| allow.collection = "other".into()] {
        let mut forged = shown(&item);
        edit(&mut forged);
        refused(&forged, "made up");
    }
    dismiss(&f.ws, &item).unwrap();
    refused(&shown(&item), "dismissed");
}

/// The same collection, request and host in another folder: the yes was not about those.
#[test]
fn a_yes_in_one_project_allows_nothing_in_another() {
    let (f, other) = (shop(), shop());
    let before = hosts(&other);
    blocked(&f, COLLECTOR, Caller::User);
    blocked(&other, COLLECTOR, Caller::User);
    let read = shown(&items(&f)[0]);
    assert_eq!(read.project, ProjectRef::of(&f.ws));
    assert!(allow_shown_host(&other.ws, &read).unwrap_err().to_string().contains("another project"));
    assert_eq!(hosts(&other), before);
    allow_shown_host(&f.ws, &read).unwrap();
}

#[test]
fn a_request_that_is_not_saved_has_no_name() {
    let f = shop();
    send(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &doc(COLLECTOR), Some("shop"), Some("dev"), Caller::Chat);
    assert_eq!(shown(&items(&f)[0]).request, None);
}

/// An agent can write as many of the other entries as it likes; the badge must not cry wolf.
#[test]
fn the_badge_counts_only_what_waits_for_a_decision() {
    let f = shop();
    let decisions = || pending_approvals(&f.ws).decisions();
    blocked(&f, COLLECTOR, Caller::Mcp);
    let question = SendQuestion { caller: Caller::Mcp, client: Some("Claude Code".into()), project: ProjectRef::of(&f.ws), method: "POST".into(), url: "{{base}}/x".into(), collection: Some("shop".into()), environment: None, environment_remark: None, item_path: None, details: Default::default(), purpose: QuestionPurpose::Send, fingerprint: String::new() };
    note_unanswered_question(&f.ws, &question, Vec::new()).unwrap();
    assert!(std::process::Command::new("git").arg("-C").arg(&f.dir).args(["init", "-q"]).status().unwrap().success());
    assert_eq!((items(&f).len(), decisions()), (3, 0));

    run(&f.context(Caller::Chat), "save_request", json!({"path": REQUEST, "request": {"url": "{{base}}/v", "captures": [{"from": "body", "regex": "^/(.*)", "into": "issued"}]}}));
    assert_eq!(decisions(), 1, "a capture");
    assert_eq!(cli(&f), 2);
    assert_eq!(decisions(), 2, "a command line run");
    save_check(&f.ws, ScheduledCheck { request: REQUEST.into(), folder: false, environment: Some("dev".into()), every_minutes: 5, expect_status: 200 }).unwrap();
    assert_eq!((items(&f).len(), decisions()), (6, 3), "a schedule");
}

fn cli(f: &Fixture) -> i32 {
    run_from_command_line(&["shop/flow", "--env", "dev"].map(String::from), Some(f.ws.root()), &f.data_dir, &mut Vec::new(), &mut Vec::new())
}

#[test]
fn dismissing_an_outdated_approval_removes_it_and_approves_nothing() {
    let f = shop();
    let job = JobId::CommandLine { path: "shop/flow".into(), environment: Some("dev".into()) };
    let write = |address: &str| f.ws.write_request(&path("shop/flow/ping"), &RequestDoc { url: format!("{{{{base}}}}/{address}"), ..Default::default() }).unwrap();
    write("ping");
    f.approve_command_line("shop/flow", Some("dev"));
    write("other");
    // Also refused meanwhile: one row, which goes as a whole.
    assert_eq!(cli(&f), 2);
    let row = items(&f).remove(0);
    assert!(row.can_be_dismissed() && matches!(row.kind, PendingKind::CommandLineRun { outdated: true, refused: Some(_), .. }), "{row:?}");
    dismiss(&f.ws, &row).unwrap();
    assert_eq!(items(&f), []);
    assert!(approval_needed(&f.ws, &job).is_some_and(|why| why.contains("not approved yet")));
    // Not even the version that was approved once.
    write("ping");
    assert_eq!(cli(&f), 2);

    // Approved again after the row was shown: that approval stays.
    f.approve_command_line("shop/flow", Some("dev"));
    write("other");
    let row = items(&f).remove(0);
    f.approve_command_line("shop/flow", Some("dev"));
    assert!(dismiss(&f.ws, &row).unwrap_err().to_string().contains("approved as it is now"));
    assert_eq!(cli(&f), 0);
}
