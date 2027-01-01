//! How often a refused value of a command secret is replaced, and which requests go out twice (security review 5, R5-5
//! and R5-6).

mod command_common;
mod common;

use command_common::{Shop, VALUE, request, shop};
use req_core::caller_policy::Caller;
use req_core::command_secret::CommandSecret;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::SendOutcome;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Runs of the command in `dev`, and requests that arrived.
fn counted(s: &Shop) -> (usize, usize) {
    (s.runs("dev"), s.seen.lock().unwrap().len())
}

/// Otherwise every send of an agent or a schedule would start the tool and send twice.
#[test]
fn a_server_that_always_refuses_causes_one_refresh_in_30_seconds() {
    let s = shop();
    s.add_environment("staging", 0);
    (1..=9).for_each(|run| s.refuse(run));
    s.send(&request());
    let refreshed = Instant::now();
    s.send(&request());
    assert_eq!(counted(&s), (2, 3));
    for caller in [Caller::Mcp, Caller::User, Caller::Schedule] {
        let outcome = s.send_as(&request(), "dev", caller);
        assert_eq!((outcome.record().status, outcome.record().retried.as_deref()), (Some(401), None), "{caller}");
    }
    assert_eq!(counted(&s), (2, 6), "the kept value, once each");
    (0..2).for_each(|_| drop(s.send_as(&request(), "staging", Caller::User)));
    assert_eq!(s.runs("staging"), 2, "each environment has its own");
    std::thread::sleep(Duration::from_secs(31).saturating_sub(refreshed.elapsed()));
    assert_eq!(s.send(&request()).record().retried.as_deref(), Some("retried after refreshing token"));
    assert_eq!(s.runs("dev"), 3);
}

/// 401 and 403 say that nothing was done. After any other status a second POST could do it twice.
#[test]
fn only_a_harmless_request_is_repeated_after_other_statuses() {
    for (method, status, repeated) in [("POST", 409, false), ("PUT", 503, false), ("PATCH", 409, false), ("DELETE", 409, false), ("post", 409, false), ("GET", 409, true), ("POST", 401, true), ("DELETE", 403, true)] {
        let s = shop();
        let store = s.f.environments("shop");
        let command = store.command_of("dev", "token").unwrap().unwrap();
        store.save_command("dev", "token", CommandSecret { refresh_on: vec![401, 403, 409, 503], ..command }).unwrap();
        let doc = RequestDoc { method: method.into(), url: format!("{{{{base}}}}/status/{status}"), ..request() };
        s.send(&doc);
        s.refuse(1);
        let outcome = s.send(&doc);
        assert_eq!((outcome.record().status, s.seen.lock().unwrap().len()), if repeated { (Some(200), 3) } else { (Some(status), 2) }, "{method} {status}");
        // The value is stale in any case: the next send has another one.
        s.send(&doc);
        assert!(s.runs("dev") == 2 && s.seen.lock().unwrap().last().unwrap().contains(&format!("{VALUE}2")), "{method} {status}");
    }
}

/// `token` from a batch file outside the project, whose next run can be another one.
fn from_batch_file(s: &Shop, text: &str) -> PathBuf {
    let file = s.f.dir.join("token.cmd");
    std::fs::write(&file, format!("@echo {text}")).unwrap();
    s.f.environments("shop").save_command("dev", "token", CommandSecret { program: file.display().to_string(), ..Default::default() }).unwrap();
    file
}

#[test]
fn a_failed_refresh_does_not_hide_that_the_request_was_sent() {
    let went_out = Some("sent once, the server answered 401; no new value for token");
    let s = shop();
    let file = from_batch_file(&s, "first-value");
    s.send(&request());
    s.refused.lock().unwrap().push("first-value".into());
    std::fs::write(&file, "@exit /b 3").unwrap();
    let outcome = s.send_as(&request(), "dev", Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Failed { .. }) && outcome.record().retried.as_deref() == went_out, "{outcome:?}");
    let row = &s.rows()[0];
    assert_eq!((row.retried.as_deref(), row.row.error.as_deref()), (went_out, Some("Couldn't get \"token\": the command failed")));

    let s = shop();
    s.f.also_allow(s.port + 1);
    let file = from_batch_file(&s, "first-value");
    let doc = RequestDoc { url: format!("http://me:{{{{token}}}}@127.0.0.1:{}/x", s.port), ..request() };
    s.send(&doc);
    s.refused.lock().unwrap().push("first-value".into());
    std::fs::write(&file, format!("@echo x@127.0.0.1:{}/", s.port + 1)).unwrap();
    let outcome = s.send(&doc);
    let error = outcome.record().error.clone().unwrap_or_default();
    assert!(error.ends_with("would change where this request goes, so it was not sent again"), "{error}");
    assert_eq!(outcome.record().retried.as_deref(), went_out);
}