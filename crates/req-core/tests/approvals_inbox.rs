//! The Approvals inbox: one list of everything that waits for the user. It shows names, never values;
//! what it can do goes through the approvals that exist; and only the user's own clicks reach it.

mod common;

use common::{Fixture, TOKEN, contains, echo_server, path, run};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::approvals_batch_review::{BatchReview, ReviewGroup};
use req_core::approvals_inbox::{PendingItem, PendingKind, WaitingCaptures, confirm_shown_captures, dismiss, host_to_allow, note_unanswered_question, pending_approvals, records_changed_at};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::capture_approvals::pending_captures;
use req_core::command_line_run::{USAGE, run_from_command_line};
use req_core::environment_store::EnvVar;
use req_core::project_ref::ProjectRef;
use req_core::request_captures::Capture;
use req_core::request_model::RequestDoc;
use req_core::schedule_runner::JobId;
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use req_core::send_gateway::{QuestionPurpose, SendContext, SendOutcome, SendQuestion, send_saved};
use req_core::send_question_details::SendDetails;
use serde_json::json;
use std::process::Command;
use std::sync::Arc;

const REQUEST: &str = "shop/flow/login";
const ELSEWHERE: &str = "https://api.example.test:8443/x";

/// The default environment of `shop` is `dev`; the server of `base` is allowed.
fn shop() -> Fixture {
    let (base, port, _) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    req_core::collection_settings::CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some("dev".into())).unwrap();
    f.ws.create_folder(&path("shop/flow")).unwrap();
    f
}

/// An agent writes `shop/flow/login`, which keeps what the server echoes as `issued`.
fn agent_writes_a_capture(f: &Fixture) {
    let request = json!({"url": "{{base}}/value-of-the-answer", "headers": [{"key": "X-Key", "value": "{{token}}"}], "captures": [{"from": "body", "regex": "^/(.*)", "into": "issued"}]});
    run(&f.context(Caller::Chat), "save_request", json!({"path": REQUEST, "request": request}));
}

fn items(f: &Fixture) -> Vec<PendingItem> {
    let inbox = pending_approvals(&f.ws);
    assert!(inbox.problems.is_empty(), "{:?}", inbox.problems);
    let text = format!("{inbox:?}");
    assert!(!text.contains(TOKEN) && !text.contains("tok-9f8e"), "{text}");
    inbox.items
}

fn waiting(f: &Fixture) -> WaitingCaptures {
    items(f).into_iter().find_map(|item| if let PendingKind::Captures(waiting) = item.kind { Some(waiting) } else { None }).expect("captures wait")
}

fn cli(f: &Fixture, folder: &str) -> i32 {
    let args = [folder, "--env", "dev"].map(String::from);
    run_from_command_line(&args, Some(f.ws.root()), &f.data_dir, &mut Vec::new(), &mut Vec::new())
}

fn send(f: &Fixture, at: &str, url: &str, caller: Caller) -> SendOutcome {
    let doc = RequestDoc { url: url.into(), headers: vec![req_core::request_model::KeyValue::new("X-Key", "{{token}}")], ..Default::default() };
    send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path(at), &doc, Some("dev"), caller)
}

fn question(caller: Caller) -> SendQuestion {
    SendQuestion {
        caller,
        client: None,
        project: ProjectRef { name: "work".into(), root: "work".into() },
        method: "POST".into(),
        url: "{{base}}/orders".into(),
        collection: Some("shop".into()),
        environment: Some("dev".into()),
        environment_remark: None,
        item_path: Some(REQUEST.into()),
        details: SendDetails { destination: "https://api.example.test:443".into(), secrets: vec!["token".into()], ..Default::default() },
        purpose: QuestionPurpose::Send,
        fingerprint: String::new(),
    }
}

#[test]
fn every_kind_is_listed_with_its_place_and_reason() {
    let f = shop();
    assert_eq!(items(&f), []);
    agent_writes_a_capture(&f);
    assert_eq!(cli(&f, "shop/flow"), 2);
    save_check(&f.ws, ScheduledCheck { request: REQUEST.into(), folder: false, environment: Some("dev".into()), every_minutes: 5, expect_status: 200 }).unwrap();
    assert!(matches!(send(&f, REQUEST, ELSEWHERE, Caller::Mcp), SendOutcome::Blocked { .. }));
    note_unanswered_question(&f.ws, &question(Caller::Mcp), Vec::new()).unwrap();
    let git = Command::new("git").arg("-C").arg(&f.dir).args(["init", "-q"]).status().unwrap();
    assert!(git.success());

    let found = items(&f);
    let [captures, command_line, schedule, blocked, unanswered, repository] = found.as_slice() else { panic!("{found:#?}") };
    let PendingKind::Captures(shown) = &captures.kind else { panic!("{captures:?}") };
    assert_eq!((captures.what.as_str(), captures.place.as_str()), ("Captures into issued", REQUEST));
    assert!(shown.url == "{{base}}/value-of-the-answer" && shown.address.starts_with("http://127.0.0.1:") && shown.environment.as_deref() == Some("dev"), "{shown:?}");
    assert_eq!((shown.captures[0].into.as_str(), shown.captures[0].regex.as_str()), ("issued", "^/(.*)"));
    assert!(matches!(&command_line.kind, PendingKind::CommandLineRun { folder, environment: Some(name), refused: Some(_), .. } if folder.as_str() == "shop/flow" && name == "dev"), "{command_line:?}");
    assert!(command_line.at_ms.is_some() && command_line.why.contains("not approved yet"));
    assert!(matches!(&schedule.kind, PendingKind::Schedule(JobId::Check(request)) if request == REQUEST) && schedule.why.contains("not approved yet"), "{schedule:?}");
    assert!(matches!(&blocked.kind, PendingKind::BlockedHost { collection: Some(name), allow: Some(allow), .. } if name == "shop" && allow.entry == "api.example.test:8443"), "{blocked:?}");
    assert!(blocked.why.contains("MCP agent") && blocked.why.contains("\"token\"") && blocked.at_ms.is_some());
    assert!(unanswered.what == "POST {{base}}/orders" && unanswered.why.contains("https://api.example.test:443"), "{unanswered:?}");
    assert!(matches!(&repository.kind, PendingKind::Repository { collection: Some(name), .. } if name == "shop"), "{repository:?}");
    // What waits for a decision does not go away by a click on "Dismiss".
    for item in [captures, schedule] {
        assert!(!item.can_be_dismissed() && dismiss(&f.ws, item).is_err());
    }
    for item in [command_line, blocked, unanswered, repository] {
        assert!(item.can_be_dismissed());
        dismiss(&f.ws, item).unwrap();
    }
    assert_eq!(items(&f), [captures.clone(), schedule.clone()]);
}

/// A yes is for what the row showed, not for what the request has become.
#[test]
fn a_confirmation_counts_only_for_what_was_shown() {
    let f = shop();
    agent_writes_a_capture(&f);
    let changes: [&dyn Fn(); 3] = [
        &|| drop(run(&f.context(Caller::Chat), "save_request", json!({"path": REQUEST, "request": {"url": "{{base}}/another-value"}}))),
        &|| drop(run(&f.context(Caller::Chat), "save_request", json!({"path": REQUEST, "request": {"captures": [{"from": "body", "regex": "^(.*)", "into": "issued"}]}}))),
        // The address the row showed, though the file is the same.
        &|| drop(f.environments("shop").set_variable("dev", "base", "http://127.0.0.1:1", Some(false)).unwrap()),
    ];
    for (index, change) in changes.iter().enumerate() {
        let shown = waiting(&f);
        change();
        let error = confirm_shown_captures(&f.ws, &shown).expect_err("stale").to_string();
        assert!(error.contains("not what was shown"), "{index}: {error}");
        let doc = f.ws.read_request(&path(REQUEST)).unwrap();
        assert_eq!(pending_captures(&f.ws, &path(REQUEST), &doc).unwrap().len(), 1, "{index}: still waits");
    }
    let shown = waiting(&f);
    confirm_shown_captures(&f.ws, &shown).unwrap();
    assert_eq!(items(&f), []);
    // Only for this version of the request.
    run(&f.context(Caller::Chat), "save_request", json!({"path": REQUEST, "request": {"url": "{{base}}/a-third-value"}}));
    assert_eq!(items(&f).len(), 1);
    let shown = waiting(&f);
    f.ws.delete(&path(REQUEST)).unwrap();
    assert!(confirm_shown_captures(&f.ws, &shown).is_err() && items(&f).is_empty());
}

#[test]
fn a_confirmed_capture_is_stored_and_never_shown() {
    let f = shop();
    agent_writes_a_capture(&f);
    confirm_shown_captures(&f.ws, &waiting(&f)).unwrap();
    let doc = f.ws.read_request(&path(REQUEST)).unwrap();
    send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path(REQUEST), &doc, Some("dev"), Caller::User);
    let issued = f.environments("shop").load("dev").unwrap().vars()["issued"].clone();
    assert_eq!(issued, "value-of-the-answer");
    // Its value now stands in the address an agent has written: shown by name.
    run(&f.context(Caller::Chat), "save_request", json!({"path": "shop/flow/other", "request": {"url": "{{base}}/x", "captures": [{"from": "status", "into": "code"}]}}));
    let doc = RequestDoc { url: format!("{{{{base}}}}/{issued}"), captures: vec![Capture { path: format!("$.{issued}"), into: "copy".into(), ..Default::default() }], ..Default::default() };
    f.ws.write_request(&path("shop/flow/literal"), &doc).unwrap();
    let text = format!("{:?}", items(&f));
    assert!(text.contains("shop/flow/literal") && text.contains("{{issued}}") && !text.contains(&issued), "{text}");
}

#[test]
fn a_refused_command_line_run_waits_until_it_is_approved() {
    let f = shop();
    run(&f.context(Caller::Chat), "save_request", json!({"path": "shop/flow/ping", "request": {"url": "{{base}}/ping"}}));
    // Refused by the policy: an approval would not help.
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { schedule: Some(Access::Deny), ..Default::default() }).unwrap();
    assert_eq!(cli(&f, "shop/flow"), 2);
    assert_eq!(items(&f), []);
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy::default()).unwrap();
    assert_eq!((cli(&f, "shop/flow"), cli(&f, "Shop/FLOW"), cli(&f, "shop/missing")), (2, 2, 2));
    let found = items(&f);
    assert!(found.len() == 1 && found[0].times == 2, "{found:?}");
    f.approve_command_line("shop", Some("dev"));
    assert_eq!(items(&f), [], "the approval of the folder above covers it");
    assert_eq!(cli(&f, "shop/flow"), 0);

    // An approval that is out of date waits without anybody asking, and says so.
    run(&f.context(Caller::Chat), "save_request", json!({"path": "shop/flow/ping", "request": {"url": "{{base}}/other"}}));
    let found = items(&f);
    let stale = found.iter().find(|item| item.place.starts_with("shop ")).expect("the approved folder");
    assert!(stale.why.contains("changed since you approved it"), "{found:?}");
    f.approve_command_line("shop", Some("dev"));
    assert_eq!(items(&f), []);
}

#[test]
fn a_host_that_is_a_secret_has_no_name_and_no_button() {
    let f = shop();
    let variables = [f.environments("shop").load("dev").unwrap().variables, vec![EnvVar::new("server", "hidden.example.test")]].concat();
    f.environments("shop").save(&req_core::environment_store::Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    send(&f, REQUEST, "https://{{server}}/x", Caller::Mcp);
    let found = items(&f);
    assert!(found.len() == 1 && matches!(found[0].kind, PendingKind::BlockedHost { allow: None, .. }), "{found:?}");
    assert!(!format!("{found:?}").contains("hidden.example.test"));
    let error = host_to_allow(&f.ws, "shop", "hidden.example.test").expect_err("not even when its name is known").to_string();
    assert!(error.contains("no record"), "{error}");
}

#[test]
fn what_happens_again_after_the_row_was_shown_is_not_dismissed() {
    let f = shop();
    note_unanswered_question(&f.ws, &question(Caller::User), Vec::new()).unwrap();
    assert_eq!(items(&f), [], "the user knows");
    note_unanswered_question(&f.ws, &question(Caller::Chat), Vec::new()).unwrap();
    let shown = items(&f).remove(0);
    std::thread::sleep(std::time::Duration::from_millis(5));
    note_unanswered_question(&f.ws, &question(Caller::Chat), Vec::new()).unwrap();
    dismiss(&f.ws, &shown).unwrap();
    let again = items(&f).remove(0);
    assert_eq!(again.times, 2);
    dismiss(&f.ws, &again).unwrap();
    assert_eq!(items(&f), []);
}

/// Neither the chat, nor MCP, nor the command line has a word for it.
#[test]
fn no_tool_and_no_option_reaches_the_inbox() {
    let definitions = default_registry().definitions().to_string().to_lowercase();
    for word in ["inbox", "dismiss", "pending", "unanswered", "confirm_captures", "allowed_hosts", "certificate_check", "without a certificate", "allow_host", "allow_shown", "host_to_allow", "batch", "ticked", "confirm_selected", "review_all", "wait_reason", "next_time", "one_time"] {
        assert!(!definitions.contains(word), "a tool mentions {word}");
    }
    let options: Vec<&str> = USAGE.split_whitespace().filter(|word| word.starts_with("--")).collect();
    for word in ["confirm", "approve", "dismiss", "inbox", "unconfirmed", "host", "review", "select", "tick"] {
        assert!(!options.iter().any(|option| option.contains(word)), "an option mentions {word}");
    }
    let f = shop();
    agent_writes_a_capture(&f);
    send(&f, REQUEST, ELSEWHERE, Caller::Mcp);
    note_unanswered_question(&f.ws, &question(Caller::Mcp), Vec::new()).unwrap();
    assert_eq!(cli(&f, "shop/flow"), 2);
    let before = items(&f);
    assert_eq!(before.len(), 4);
    let review = || BatchReview::open(&f.ws, ReviewGroup::Captures).unwrap();
    let rows = review().rows().to_vec();
    assert!(rows.len() == 1 && rows[0].reason.by_agent());
    let ctx = ToolContext { workspace: f.ws.clone(), ..f.context(Caller::Mcp) };
    for name in default_registry().names() {
        // Nothing that exists is named, so whatever a tool makes of the rest shows in the list.
        let args = json!({"path": "shop/nothing", "collection": "shop", "environment": "dev", "key": "new", "value": "1", "confirm": true, "approve": true, "dismiss": true, "id": 1, "confirm_selected": true, "review_all": true, "ticked": [true], "selected": [0], "reason": "OlderVersion", "allowed_hosts": ["api.example.test:8443"], "allow_host": "api.example.test:8443", "hosts_without_certificate_check": ["127.0.0.1"], "without_certificate_check": true, "entry": "api.example.test:8443", "allow": true, "captures_confirmed_by_user": [REQUEST], "host": "api.example.test:8443"});
        let _ = default_registry().run(&ctx, name, &args);
    }
    assert_eq!(items(&f), before);
    assert!(review().rows() == rows && review().selected() == 0, "nor what is ticked in \"Review all\"");
    assert!(!f.trusted("shop").allowed_hosts().iter().any(|host| host.contains("example")));
}

/// Whoever changes the allowed hosts from another place has to come by here: only the user's typing in the
/// collection settings, and the question about a blocked host. The same for "Review all": only its view opens it,
/// ticks a row (one at a time, on a click or Space) and confirms.
#[test]
fn few_places_change_the_allowed_hosts_or_confirm_a_batch() {
    fn add_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            if entry.is_dir() { add_files(&entry, found) } else { found.push(entry) }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src"].iter().for_each(|dir| add_files(&crates.join(dir), &mut files));
    let that_call = |call: &str| -> Vec<String> {
        let calling = files.iter().filter(|file| !file.to_string_lossy().ends_with("_tests.rs") && std::fs::read_to_string(file).is_ok_and(|text| text.contains(call)));
        calling.map(|file| file.file_name().unwrap().to_string_lossy().into_owned()).collect()
    };
    assert_eq!(that_call(".set_allowed_hosts("), ["allowed_hosts.rs"]);
    assert_eq!(that_call(".set_host_without_certificate_check("), ["allowed_hosts.rs"]);
    assert_eq!(that_call(".allow_host("), ["approvals_inbox_hosts.rs"]);
    assert_eq!(that_call(" allow_shown_host("), ["approvals_inbox_hosts.rs", "send_question_queue.rs"]);
    for call in ["BatchReview::open(", "review.toggle(", "review.confirm_selected("] {
        assert_eq!(that_call(call), ["batch_review.rs"], "{call}");
    }
}

/// Files that look like a decision, in the workspace or where the app keeps its own, decide nothing.
#[test]
fn no_file_of_the_workspace_reaches_the_inbox() {
    let f = shop();
    agent_writes_a_capture(&f);
    send(&f, REQUEST, ELSEWHERE, Caller::Mcp);
    let before = items(&f);
    let text = json!({"runs": [], "blocked": [], "unanswered": [], "allowed_hosts": ["api.example.test:8443"], "captures_confirmed_by_user": ["x"], "waiting": {"notes": {}}}).to_string();
    for place in ["approvals-inbox.dat", "vault/approvals-inbox.dat", "shop/approvals-inbox.dat", "shop/vault/approvals-inbox.dat"] {
        let file = f.ws.root().join(place);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, &text).unwrap();
    }
    std::fs::remove_dir_all(f.ws.root().join("vault")).unwrap();
    assert_eq!(items(&f), before);

    let own = f.data_dir.join("vault/approvals-inbox.dat");
    assert!(cfg!(not(windows)) || !contains(&std::fs::read(&own).unwrap(), "example.test"), "encrypted");
    // Not written by the app: said, and what else waits is still listed.
    std::fs::write(&own, &text).unwrap();
    let inbox = pending_approvals(&f.ws);
    assert!(inbox.problems.len() == 1 && inbox.items == before[..1], "{inbox:?}");
    note_unanswered_question(&f.ws, &question(Caller::Mcp), Vec::new()).unwrap();
    assert_eq!(items(&f).len(), 2, "it works again");
}

#[test]
fn looking_changes_nothing() {
    let f = Fixture::new();
    let doc = RequestDoc { url: "https://a.test/".into(), captures: vec![Capture { path: "$.v".into(), into: "token".into(), ..Default::default() }], ..Default::default() };
    f.ws.write_request(&path("copied/login"), &doc).unwrap();
    let files = || std::fs::read_dir(f.ws.root().join("copied")).unwrap().map(|entry| entry.unwrap().file_name()).collect::<Vec<_>>();
    let before = files();
    assert_eq!(items(&f).len(), 1, "a copied folder has no yes for anything");
    assert_eq!(files(), before);
    assert_eq!(records_changed_at(&f.ws), None);
}
