//! Values of command secrets stay hidden when the app that got them is gone (security review 5, R5-1). The app before
//! the restart is a process of its own, so nothing of it is left in the memory of the one that reads the value back.

mod command_common;
mod common;

use command_common::{Shop, VALUE, assert_hidden, fixture_command, shop};
use common::{contains, path};
use req_core::caller_policy::Caller;
use req_core::chat_composer_projects::secrets_of_projects;
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::workspace_store::Workspace;
use std::path::Path;
use std::sync::Arc;

const EARLIER_APP: &str = "REQ_TEST_EARLIER_APP";

/// Keeps what is posted and gives it back to every GET.
fn notes_server() -> u16 {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        let mut note = String::new();
        for mut request in server.incoming_requests() {
            if *request.method() == tiny_http::Method::Post {
                note.clear();
                let _ = request.as_reader().read_to_string(&mut note);
            }
            let _ = request.respond(tiny_http::Response::from_string(note.clone()));
        }
    });
    port
}

fn sent(ctx: &SendContext, doc: &RequestDoc, environment: &str, caller: Caller) -> SendOutcome {
    let outcome = send_saved(ctx, &path("shop/note"), doc, Some(environment), caller);
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    outcome
}

/// Not a test of its own: the app before the restart. An agent stores the value on an allowed server.
#[test]
#[ignore = "started by the other tests of this file"]
fn earlier_app() {
    let Ok(job) = std::env::var(EARLIER_APP) else { return };
    let (port, dir) = job.split_once('|').unwrap();
    let ws = Workspace::open(Path::new(dir).join("workspace")).unwrap().with_data_dir(Path::new(dir).join("data"));
    let body = RequestBody::Raw { content_type: "text/plain".into(), text: "{{token}}".into() };
    let doc = RequestDoc { method: "POST".into(), url: format!("http://127.0.0.1:{port}/notes"), body, ..Default::default() };
    sent(&SendContext::new(ws, Arc::new(|_| true)), &doc, "dev", Caller::Mcp);
}

/// A shop whose command ran once, in a process that has ended. Returns the port of the server that has the value.
fn after_a_restart() -> (Shop, u16) {
    let s = shop();
    s.add_environment("staging", 0);
    let port = notes_server();
    s.f.also_allow(port);
    let mut app = std::process::Command::new(std::env::current_exe().unwrap());
    app.args(["--exact", "earlier_app", "--ignored"]).env(EARLIER_APP, format!("{port}|{}", s.f.dir.display())).stdout(std::process::Stdio::null());
    assert!(app.status().unwrap().success());
    assert_eq!(s.runs("dev"), 1);
    (s, port)
}

fn hidden(s: &Shop) -> String {
    secrets_of_projects(std::slice::from_ref(&s.f.ws)).unwrap().mask(&format!("{VALUE}1"))
}

#[test]
fn a_value_of_an_earlier_start_is_masked() {
    let (s, port) = after_a_restart();
    let read = RequestDoc { url: format!("http://127.0.0.1:{port}/notes"), ..Default::default() };
    // An agent, one that uses another environment, and the user, whose answer goes into the log as well.
    for (environment, caller) in [("dev", Caller::Mcp), ("staging", Caller::Chat), ("dev", Caller::User)] {
        let outcome = sent(&s.ctx, &read, environment, caller);
        assert_eq!(outcome.record().response_body.as_deref(), Some("{{token}}"), "{caller}");
        assert_hidden(&outcome, VALUE);
    }
    assert_eq!((s.runs("dev"), s.runs("staging")), (1, 0), "it hides the value and starts nothing");
    assert_eq!(s.rows().len(), 3);
    for file in std::fs::read_dir(&s.f.dir).unwrap().chain(std::fs::read_dir(s.f.data_dir.join("vault")).unwrap()).map(|entry| entry.unwrap().path()).filter(|file| file.is_file()) {
        assert!(!contains(&std::fs::read(&file).unwrap(), VALUE), "{}", file.display());
    }
    // An agent that writes the value out is refused like with any other secret.
    let guess = RequestDoc { headers: vec![KeyValue::new("X-Guess", format!("{VALUE}1"))], ..read };
    let outcome = send_saved(&s.ctx, &path("shop/note"), &guess, Some("dev"), Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }), "{outcome:?}");
}

/// It is kept to hide it. A send gets a new one.
#[test]
fn a_value_of_an_earlier_start_is_never_sent() {
    let (s, _) = after_a_restart();
    s.send(&command_common::request());
    assert_eq!((s.runs("dev"), s.seen.lock().unwrap().join("")), (2, format!("/orders {VALUE}2 ")));
}

#[test]
fn it_follows_its_variable_and_goes_with_the_command() {
    let (s, _) = after_a_restart();
    let store = s.f.environments("shop");
    store.forget_command("dev", "token").unwrap();
    store.save_command("dev", "token", fixture_command(&["print", "another-1"])).unwrap();
    assert_eq!(hidden(&s), "{{token}}", "a value the user forgot or replaced may still be valid");
    let base = store.load("dev").unwrap().variables;
    let mut edited = base.clone();
    edited[1].key = "key".into();
    store.save_edits("dev", &base, edited).unwrap();
    store.rename("dev", "test").unwrap();
    assert_eq!(hidden(&s), "{{key}}");
    store.delete_command("test", "key").unwrap();
    assert_eq!(hidden(&s), format!("{VALUE}1"));
}
