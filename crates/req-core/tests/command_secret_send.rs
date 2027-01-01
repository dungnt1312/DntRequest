//! Command secrets in real sends: when the command runs, who shares its value, what a 401 does, and that neither the
//! value nor its stand-in shows up where it must not.

mod command_common;
mod common;

use command_common::{VALUE, assert_hidden, edit_file, fixture_command, request, shop, shop_with};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_composer_projects::secrets_of_projects;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::send_gateway::{SendOutcome, send_saved};
use req_core::send_record::SendResult;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn with_url(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), ..request() }
}

fn with_body(doc: RequestDoc) -> RequestDoc {
    RequestDoc { method: "POST".into(), body: RequestBody::Raw { content_type: "text/plain".into(), text: "key={{token}}".into() }, ..doc }
}

fn error_of(outcome: &SendOutcome) -> String {
    match outcome {
        SendOutcome::Failed { error, .. } => error.clone(),
        SendOutcome::Denied { reason, .. } | SendOutcome::Blocked { reason, .. } => reason.clone(),
        SendOutcome::Sent { .. } => panic!("it was sent: {outcome:?}"),
    }
}

/// For many at once: tiny_http may leave a new connection waiting for a thread that an open one keeps.
fn one_off() -> RequestDoc {
    let mut doc = request();
    doc.headers.push(KeyValue::new("Connection", "close"));
    doc
}

fn at_once<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let work = &work;
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..count).map(|n| scope.spawn(move || work(n))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    })
}

#[test]
fn a_send_carries_the_value() {
    let s = shop();
    let outcome = s.send(&with_body(with_url("{{base}}/orders?k={{token}}")));
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    assert_eq!(*s.seen.lock().unwrap(), [format!("/orders?k={VALUE}1 {VALUE}1 key={VALUE}1")]);
    assert_hidden(&outcome, VALUE);
    let record = outcome.record();
    assert_eq!(record.response_body.as_deref(), Some("/orders?k={{token}} {{token}} key={{token}}"));
    assert_eq!((record.request_body.as_deref(), record.retried.as_deref()), (Some("key={{token}}"), None));
    s.send(&request());
    assert_eq!(s.runs("dev"), 1, "the value is kept");
}

/// T18: a send the policy refuses starts nothing.
#[test]
fn a_denied_send_runs_no_command() {
    let s = shop();
    let deny = CallerPolicy { mcp: Some(Access::Deny), ..Default::default() };
    s.f.trusted("shop").set_environment_policy("dev", false, deny).unwrap();
    let outcome = s.send_as(&request(), "dev", Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().len()), (0, 0));
}

#[test]
fn a_no_to_the_question_runs_no_command() {
    let s = shop_with(0, false);
    s.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    assert!(matches!(s.send_as(&request(), "dev", Caller::Chat), SendOutcome::Denied { .. }));
    assert_eq!((s.asked.lock().unwrap().len(), s.runs("dev"), s.seen.lock().unwrap().len()), (1, 0, 0));
}

#[test]
fn the_question_lists_the_command_secret() {
    let s = shop();
    s.f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    for estimate in [true, false] {
        assert!(matches!(s.send_as(&with_body(request()), "dev", Caller::Chat), SendOutcome::Sent { .. }));
        let question = s.asked.lock().unwrap().pop().unwrap();
        assert_eq!((&question.details.secrets[..], question.details.body_is_estimate), (&["token".to_string()][..], estimate));
        assert_eq!(question.details.destination, format!("http://127.0.0.1:{}", s.port));
    }
}

#[test]
fn not_sent_to_a_host_that_is_not_allowed() {
    let s = shop();
    s.f.trusted("shop").set_allowed_hosts(vec!["api.example.test".into()]).unwrap();
    for caller in [Caller::User, Caller::Mcp] {
        let outcome = s.send_as(&request(), "dev", caller);
        assert!(matches!(outcome, SendOutcome::Blocked { .. }) && error_of(&outcome).contains("token"), "{outcome:?}");
    }
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().len()), (0, 0));
}

/// The user could not be told where the request goes, and the command would have to run to know it.
#[test]
fn a_command_value_is_never_the_host() {
    let s = shop();
    for url in ["{{token}}/x", "http://{{token}}/x", "http://api{{token}}.test/x", "http://127.0.0.1:{{token}}/x"] {
        let error = error_of(&s.send(&with_url(url)));
        assert!(error.contains("cannot be the host"), "{url}: {error}");
    }
    assert_eq!(s.runs("dev"), 0);
}

/// `http://me:<value>@allowed/` with a value that holds an `@` and a host of its own.
#[test]
fn a_value_that_moves_the_request_is_not_sent() {
    let s = shop();
    let (elsewhere, other) = command_common::server(Default::default());
    s.f.also_allow(elsewhere);
    s.f.environments("shop").save_command("dev", "token", fixture_command(&["print", &format!("x@127.0.0.1:{elsewhere}/")])).unwrap();
    let outcome = s.send(&RequestDoc { url: format!("http://me:{{{{token}}}}@127.0.0.1:{}/x", s.port), ..Default::default() });
    assert!(error_of(&outcome).contains("would change where this request goes"), "{outcome:?}");
    assert!(s.seen.lock().unwrap().is_empty() && other.lock().unwrap().is_empty());
}

#[test]
fn ten_sends_one_run() {
    let s = shop_with(400, true);
    let sent = at_once(10, |_| s.send(&one_off()));
    assert!(sent.iter().all(|outcome| matches!(outcome, SendOutcome::Sent { .. })));
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().len()), (1, 10));
}

#[test]
fn two_environments_run_it_twice() {
    let s = shop_with(200, true);
    s.add_environment("staging", 200);
    at_once(4, |n| drop(s.send_as(&one_off(), if n % 2 == 0 { "dev" } else { "staging" }, Caller::User)));
    assert_eq!((s.runs("dev"), s.runs("staging")), (1, 1));
}

#[test]
fn a_401_refreshes_once_and_logs_one_row() {
    let s = shop();
    s.send(&request());
    s.refuse(1);
    let outcome = s.send(&request());
    assert_eq!(outcome.record().status, Some(200), "{outcome:?}");
    assert_eq!(outcome.record().retried.as_deref(), Some("retried after refreshing token"));
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().len()), (2, 3));
    let rows = s.rows();
    assert_eq!(rows.len(), 2, "one row per send");
    assert_eq!((rows[0].retried.as_deref(), rows[0].row.status, rows[1].retried.as_deref()), (Some("retried after refreshing token"), Some(200), None));
    // Of the answer that was dropped nothing is recorded.
    assert!(!format!("{:?}", rows[0]).contains("401"), "{:?}", rows[0]);
}

/// Ten sends that were refused with the same value get the same new one.
#[test]
fn ten_refused_sends_run_it_once_more() {
    let s = shop_with(300, true);
    s.send(&request());
    s.refuse(1);
    let sent = at_once(10, |_| s.send(&one_off()));
    assert!(sent.iter().all(|outcome| outcome.record().status == Some(200)), "{sent:?}");
    assert_eq!(s.runs("dev"), 2);
}

#[test]
fn a_fresh_value_is_not_refreshed() {
    let s = shop();
    s.refuse(1);
    let outcome = s.send(&request());
    assert_eq!((outcome.record().status, outcome.record().retried.as_deref()), (Some(401), None));
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().len()), (1, 1));
}

#[test]
fn a_second_401_is_the_answer() {
    let s = shop();
    s.send(&request());
    (1..=5).for_each(|run| s.refuse(run));
    let outcome = s.send(&request());
    assert_eq!(outcome.record().status, Some(401));
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().len(), s.rows().len()), (2, 3, 2));
}

/// T22: a server may repeat the value it no longer takes, and it may stand in a chat.
#[test]
fn the_old_value_stays_masked() {
    let s = shop();
    s.send(&request());
    s.refuse(1);
    s.send(&request());
    let old = format!("{VALUE}1");
    let pasted = RequestDoc { url: format!("{{{{base}}}}/late?old={old}"), headers: vec![KeyValue::new("X-Note", old.clone())], ..Default::default() };
    let outcome = s.send(&pasted);
    assert!(outcome.record().response_body.as_deref().unwrap().contains("old={{token}}"), "{outcome:?}");
    assert_hidden(&outcome, VALUE);
    // A chat beside another project hides the values of both.
    let union = || secrets_of_projects(&[common::Fixture::new().ws.clone(), s.f.ws.clone()]).unwrap();
    assert_eq!(union().mask(&format!("{old} and {VALUE}2")), "{{token}} and {{token}}");
    s.f.environments("shop").forget_command("dev", "token").unwrap();
    assert_eq!(union().mask(&format!("{VALUE}2")), "{{token}}");
    s.send(&request());
    assert_eq!(s.runs("dev"), 3, "it was forgotten, so it ran again");
}

/// Whatever goes wrong, what stood in for the value reaches neither a server nor the log.
#[test]
fn a_stand_in_never_leaves() {
    let s = shop();
    let hex = regex::Regex::new("[0-9a-f]{32}").unwrap();
    let store = s.f.environments("shop");
    let ways = [("the command failed", Some(fixture_command(&["fail", "3", "please sign in"]))), ("it printed nothing", Some(fixture_command(&["print", ""]))), ("it is not set on this computer", None)];
    for (reason, command) in ways {
        match command {
            Some(command) => store.save_command("dev", "token", command).unwrap(),
            None => s.unset(),
        }
        for caller in [Caller::User, Caller::Mcp] {
            let outcome = s.send_as(&with_body(request()), "dev", caller);
            let public = format!("Couldn't get \"token\": {reason}");
            assert!(error_of(&outcome).starts_with(&public), "{outcome:?}");
            assert_eq!(outcome.record().error.as_deref(), Some(public.as_str()));
            assert!(!hex.is_match(&serde_json::to_string(outcome.record()).unwrap()), "{outcome:?}");
        }
    }
    assert!(s.seen.lock().unwrap().is_empty());
    let rows = format!("{:?}", s.rows());
    assert!(!hex.is_match(&rows) && !rows.contains("please sign in"), "{rows}");
}

/// T23: what the command said is for the user's own screen.
#[test]
fn agents_get_no_output_of_the_command() {
    let s = shop();
    s.f.environments("shop").set_variable("dev", "other", "known-secret-1", None).unwrap();
    s.f.environments("shop").save_command("dev", "token", fixture_command(&["fail", "3", "no account, key known-secret-1"])).unwrap();
    assert_eq!(error_of(&s.send(&request())), "Couldn't get \"token\": the command failed (exit code 3)\nno account, key {{other}}");
    for caller in [Caller::Chat, Caller::Mcp, Caller::Schedule] {
        assert_eq!(error_of(&s.send_as(&request(), "dev", caller)), "Couldn't get \"token\": the command failed");
    }
    let ctx = req_core::api_tool_registry::ToolContext { log: Some(s.log.clone()), confirm_send: Arc::new(|_| true), ..s.f.context(Caller::Mcp) };
    s.f.ws.write_request(&common::path("shop/orders"), &request()).unwrap();
    let answer = common::run_error(&ctx, "send_request", serde_json::json!({"path": "shop/orders", "environment": "dev"}));
    assert_eq!(answer, "Couldn't get \"token\": the command failed");
}

#[test]
fn a_broken_command_is_not_started_for_every_request_of_an_agent() {
    let s = shop();
    let file = s.f.dir.join("broken");
    // The number of the run alone is too short for a secret.
    s.f.environments("shop").save_command("dev", "token", fixture_command(&["count", file.to_str().unwrap(), "0", ""])).unwrap();
    let runs = || std::fs::read_to_string(&file).unwrap().lines().count();
    for _ in 0..3 {
        assert!(error_of(&s.send_as(&request(), "dev", Caller::Mcp)).contains("too short"));
    }
    assert_eq!(runs(), 1);
    s.send(&request());
    assert_eq!(runs(), 2, "the user who presses Send gets another try");
}

#[test]
fn cancel_ends_the_command() {
    let s = shop();
    let mark = s.f.dir.join("survivor");
    s.f.environments("shop").save_command("dev", "token", fixture_command(&["tree", mark.to_str().unwrap(), "9000"])).unwrap();
    let send = |cancel: &Arc<AtomicBool>| {
        let mut ctx = s.ctx.clone();
        ctx.cancel = Some(cancel.clone());
        send_saved(&ctx, &common::path("shop/orders"), &request(), Some("dev"), Caller::User)
    };
    let cancels = [Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false))];
    let started = Instant::now();
    let outcomes = std::thread::scope(|scope| {
        let sends: Vec<_> = cancels.iter().map(|cancel| scope.spawn(|| (send(cancel), started.elapsed()))).collect();
        for cancel in &cancels {
            std::thread::sleep(Duration::from_millis(600));
            cancel.store(true, Ordering::SeqCst);
        }
        sends.into_iter().map(|send| send.join().unwrap()).collect::<Vec<_>>()
    });
    for (outcome, took) in &outcomes {
        assert!(outcome.record().outcome == SendResult::Cancelled && *took < Duration::from_secs(8), "{outcome:?} {took:?}");
    }
    assert!(outcomes[1].1 > Duration::from_millis(1100), "one that still waits keeps the command alive");
    std::thread::sleep(Duration::from_secs(11).saturating_sub(started.elapsed()));
    assert!(!mark.exists() && s.seen.lock().unwrap().is_empty());
}

/// Nobody knew the value when the agent's text was checked; once it is known a guess is refused and tells nothing.
#[test]
fn an_agent_that_writes_the_value_out_is_refused() {
    let s = shop();
    let guess = RequestDoc { headers: vec![KeyValue::new("X-Key", "{{token}}"), KeyValue::new("X-Guess", format!("{VALUE}1"))], ..request() };
    let outcome = s.send_as(&guess, "dev", Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
    assert!(outcome.record().request_headers.iter().all(|(_, value)| value == "(not recorded)"), "{:?}", outcome.record());
    assert!(s.seen.lock().unwrap().is_empty());
}

#[test]
fn basic_auth_and_an_assertion_use_the_value() {
    let s = shop();
    let assertions = serde_json::from_value(serde_json::json!([{"subject": "body", "operator": "contains", "expected": "{{token}}"}])).unwrap();
    let doc = RequestDoc { auth: AuthConfig::Basic { username: "me".into(), password: "{{token}}".into() }, assertions, ..request() };
    let outcome = s.send(&doc);
    assert!(outcome.record().tests.iter().all(|test| test.passed) && outcome.record().tests.len() == 1, "{outcome:?}");
    assert!(outcome.record().request_headers.contains(&("Authorization".to_string(), "Basic {{token}}".to_string())), "{outcome:?}");
    assert_hidden(&outcome, VALUE);
}

/// Who can write the environment file can neither turn the command off nor put a value in its place.
#[test]
fn a_file_cannot_replace_the_command() {
    let s = shop();
    edit_file(&s.f, "dev", "token", |row| {
        row["source"] = "value".into();
        row["secret"] = false.into();
        row["value"] = "token-of-somebody".into();
    });
    s.send(&request());
    assert_eq!(*s.seen.lock().unwrap(), [format!("/orders {VALUE}1 ")]);
    let known = s.f.environments("shop").load("dev").unwrap().variables;
    assert!(known.iter().all(|v| !v.value.contains("somebody")));
}
