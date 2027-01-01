//! Captures that were there before the app asked about them may be an agent's, so they wait for the
//! user once per request. The vaults here are rewritten to what older versions left on disk.

mod common;

use common::{Fixture, TOKEN, path, run};
use req_core::capture_approvals::{confirm_captures, pending_captures};
use req_core::caller_policy::Caller;
use req_core::command_line_run::run_from_command_line;
use req_core::request_captures::Capture;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::{JobId, RunnerTiming, ScheduleRunner};
use req_core::scheduled_check_store::{ScheduledCheck, save_check};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::windows_dpapi_secret::{protect, unprotect};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ISSUED: &str = "issued-by-the-server-1";
const REQUEST: &str = "shop/flow/login";
const NOTE: &str = "capture not stored (needs confirmation): token";

/// `shop/flow/login` takes a new value for the secret `token` from the answer.
fn setup() -> (Fixture, RequestDoc) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let _ = request.respond(tiny_http::Response::from_string(json!({"v": ISSUED}).to_string()));
        }
    });
    let f = Fixture::new();
    let base = format!("http://127.0.0.1:{port}");
    f.shop_dev(&base, port);
    let capture = Capture { path: "$.v".into(), into: "token".into(), ..Default::default() };
    let doc = RequestDoc { url: format!("{base}/login"), captures: vec![capture], ..Default::default() };
    f.ws.create_folder(&path("shop/flow")).unwrap();
    f.ws.write_request(&path(REQUEST), &doc).unwrap();
    (f, doc)
}

fn edit_vault(f: &Fixture, edit: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    let file = std::fs::read_dir(f.data_dir.join("vault")).unwrap().map(|entry| entry.unwrap().path()).find(|file| file.extension().is_some_and(|e| e == "vault")).unwrap();
    let mut data: Value = serde_json::from_slice(&unprotect(&std::fs::read(&file).unwrap()).unwrap()).unwrap();
    edit(data.as_object_mut().unwrap());
    std::fs::write(&file, protect(&serde_json::to_vec(&data).unwrap()).unwrap()).unwrap();
}

/// Without any record of confirmations; returns the one there was.
fn forget_confirmations(f: &Fixture) -> Value {
    let mut known = Value::Null;
    edit_vault(f, |data| {
        for field in ["captures_known", "confirmed_captures", "captures_confirmed_by_user"] {
            known = data.remove(field).filter(Value::is_array).unwrap_or(known.take());
        }
    });
    known
}

fn token(f: &Fixture) -> String {
    f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == "token").unwrap().value
}

fn send(f: &Fixture, doc: &RequestDoc, caller: Caller) -> SendOutcome {
    let mut context = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    context.caller_detail = Some("test".into());
    send_saved(&context, &path(REQUEST), doc, Some("dev"), caller)
}

fn assert_waits_until_confirmed(f: &Fixture, doc: &RequestDoc) {
    let at = path(REQUEST);
    assert_eq!(pending_captures(&f.ws, &at, doc).unwrap(), doc.captures);
    for caller in [Caller::User, Caller::Chat, Caller::Schedule] {
        let sent = send(f, doc, caller);
        assert!(matches!(sent, SendOutcome::Sent { .. }), "{caller}: the request itself is sent");
        let result = &sent.record().captures[0];
        assert!(result.error.is_none() && result.warning.as_ref().unwrap().contains("has not confirmed"), "{caller}: {result:?}");
        assert!(!format!("{:?}", sent.record()).contains(ISSUED), "{caller}: hidden all the same");
        assert_eq!(token(f), TOKEN, "{caller}");
    }
    confirm_captures(&f.ws, &at, doc, &[]).unwrap();
    assert!(pending_captures(&f.ws, &at, doc).unwrap().is_empty(), "asked once");
    send(f, doc, Caller::User);
    assert_eq!(token(f), ISSUED);
}

#[test]
fn a_capture_from_before_this_version_waits_for_the_user() {
    let (f, doc) = setup();
    forget_confirmations(&f);
    assert_waits_until_confirmed(&f, &doc);
}

/// The first builds with confirmations wrote a yes for every capture they found.
#[test]
fn a_yes_that_an_earlier_build_filled_in_does_not_count() {
    let (f, doc) = setup();
    confirm_captures(&f.ws, &path(REQUEST), &doc, &[]).unwrap();
    let filled_in = forget_confirmations(&f);
    assert_eq!(filled_in.as_array().unwrap().len(), 1);
    edit_vault(&f, |data| {
        data.insert("confirmed_captures".into(), filled_in);
        data.insert("captures_known".into(), true.into());
    });
    assert_waits_until_confirmed(&f, &doc);
}

/// Up to version 0.4.0 a yes was to all of the request. It goes on counting, and the first send makes one of today's of
/// it, so that an edit of the body does not ask either.
#[test]
fn a_yes_to_the_whole_request_goes_on_counting() {
    use sha2::{Digest, Sha256};
    let (f, doc) = setup();
    let at = path(REQUEST);
    let origin = doc.url.trim_end_matches("/login");
    let destination = format!(r#"{{"environment":"dev","origin":"{origin}","proxy":"","variables":[]}}"#);
    let sent = RequestDoc { captures: Vec::new(), ..doc.clone() };
    let text = format!("[{},{},{destination}]", serde_json::to_string(&sent).unwrap(), serde_json::to_string(&doc.captures[0]).unwrap());
    let old: String = Sha256::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
    confirm_captures(&f.ws, &at, &doc, &[]).unwrap();
    edit_vault(&f, |data| drop(data.insert("captures_confirmed_by_user".into(), json!([old]))));
    assert!(pending_captures(&f.ws, &at, &doc).unwrap().is_empty());
    let edited = RequestDoc { method: "PUT".into(), ..doc.clone() };
    assert_eq!(pending_captures(&f.ws, &at, &edited).unwrap().len(), 1, "nothing tells what the old yes was to");
    send(&f, &doc, Caller::User);
    assert_eq!(token(&f), ISSUED);
    assert!(pending_captures(&f.ws, &at, &edited).unwrap().is_empty());
    let elsewhere = RequestDoc { url: format!("{origin}/other"), ..doc };
    assert_eq!(pending_captures(&f.ws, &at, &elsewhere).unwrap().len(), 1);
}

fn cli(f: &Fixture, more: &[&str]) -> (i32, String) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let args: Vec<String> = ["shop/flow", "--env", "dev"].iter().chain(more).map(|arg| arg.to_string()).collect();
    let code = run_from_command_line(&args, Some(f.ws.root()), &f.data_dir, &mut out, &mut errors);
    let text = String::from_utf8([out, errors].concat()).unwrap();
    assert!(!text.contains(ISSUED) && !text.contains(TOKEN), "{code}: {text}");
    (code, text)
}

/// The approval of the folder still stands; only what the capture would store waits, and the exit
/// code says so.
#[test]
fn an_approved_command_line_run_goes_on_without_the_old_capture() {
    let (f, doc) = setup();
    f.approve_command_line("shop/flow", Some("dev"));
    forget_confirmations(&f);
    let xml = f.dir.join("out.xml").to_string_lossy().into_owned();
    let (code, text) = cli(&f, &["--allow-overwrite-secrets", "--report", "junit", &xml]);
    assert_eq!(code, 3, "{text}");
    assert!(text.contains(NOTE) && text.contains("PASS") && text.contains("1 capture not stored") && text.contains("Approvals"), "{text}");
    assert!(std::fs::read_to_string(&xml).unwrap().contains(NOTE));
    assert_eq!(token(&f), TOKEN);
    confirm_captures(&f.ws, &path(REQUEST), &doc, &[]).unwrap();
    let (code, text) = cli(&f, &["--allow-overwrite-secrets"]);
    assert!(code == 0 && !text.contains("not stored"), "{code}: {text}");
    assert_eq!(token(&f), ISSUED);
}

/// The missing value is the likely cause of what fails later, so its code wins over 1.
#[test]
fn the_exit_code_of_an_unconfirmed_capture_wins_over_a_failure() {
    let (f, _) = setup();
    f.ws.write_request(&path("shop/flow/z fails"), &RequestDoc { url: "http://127.0.0.1:1/".into(), ..Default::default() }).unwrap();
    f.approve_command_line("shop/flow", Some("dev"));
    assert_eq!(cli(&f, &[]).0, 1, "the secret is protected, which is not the same thing");
    forget_confirmations(&f);
    let (code, text) = cli(&f, &[]);
    assert!(code == 3 && text.contains("ERROR") && text.contains(NOTE), "{code}: {text}");
    // Nothing switches this off.
    let (code, text) = cli(&f, &["--allow-unconfirmed-captures"]);
    assert!(code == 2 && text.contains("unknown option") && text.contains("3 a capture was not stored"), "{code}: {text}");
}

#[test]
fn the_report_an_agent_reads_marks_the_capture_that_was_not_stored() {
    let (f, doc) = setup();
    let mut ctx = f.context(Caller::Chat);
    ctx.confirm_send = Arc::new(|_| true);
    let run_folder = || run(&ctx, "run_collection", json!({"path": "shop/flow", "environment": "dev"}));
    let report = run_folder();
    let (note, summary) = (report["results"][0]["note"].as_str(), &report["summary"]);
    assert_eq!((note, summary["captures_not_stored"].as_u64(), summary["passed"].as_u64()), (Some(NOTE), Some(1), Some(1)), "{report}");
    assert_eq!(report["success"], false);
    let stored = run(&ctx, "read_run_report", json!({"id": report["id"]}));
    assert_eq!(stored["results"][0]["note"], NOTE);
    assert_eq!(stored["results"][0]["captures"][0]["needs_confirmation"], true);
    assert_eq!(run(&ctx, "read_run_report", json!({}))["runs"][0]["success"], false);
    assert!(!report.to_string().contains(ISSUED));
    confirm_captures(&f.ws, &path(REQUEST), &doc, &[]).unwrap();
    let report = run_folder();
    assert!(report["success"] == true && report["results"][0]["note"].is_null() && report["summary"]["captures_not_stored"] == 0, "{report}");
}

/// Both kinds of a check: one request, and a folder.
#[test]
fn a_scheduled_check_tells_that_a_capture_was_not_stored() {
    for (request, folder) in [(REQUEST, false), ("shop/flow", true)] {
        let (f, _) = setup();
        save_check(&f.ws, ScheduledCheck { request: request.into(), folder, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
        let job = JobId::Check(request.into());
        prepare_approval(&f.ws, &job).unwrap().commit(&f.ws).unwrap();
        forget_confirmations(&f);
        let log = Arc::new(RequestLog::open(&f.data_dir.join("monitor.sqlite")).unwrap());
        let runner = ScheduleRunner::start(log, RunnerTiming::default(), Arc::new(|_| {})).unwrap();
        runner.set_workspace(Some(f.ws.clone()));
        let deadline = Instant::now() + Duration::from_secs(20);
        let error = loop {
            let state = runner.states().get(&job).cloned().unwrap_or_default();
            if state.last_run_ms.is_some() {
                break state.last_error;
            }
            assert!(Instant::now() < deadline, "{request} did not run");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(error.as_ref().is_some_and(|error| error.contains("capture not stored (needs confirmation)") && error.contains(request)), "{request}: {error:?}");
        assert_eq!(token(&f), TOKEN);
    }
}
