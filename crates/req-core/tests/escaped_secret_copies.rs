//! M2: a secret that is JSON-escaped in a response is hidden in everything made from the parsed body.

mod common;

use common::Fixture;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::json_tree_rows::value_text;
use req_core::request_model::RequestDoc;
use req_core::response_markdown_snippet::markdown_snippet;
use req_core::send_gateway::{SendContext, send};
use std::sync::Arc;

const SECRET: &str = "p\"4ss/w\u{f6}rd-of-shop";

#[test]
fn copies_of_a_parsed_body_never_hold_an_escaped_secret() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let thread = std::thread::spawn(move || {
        let body = format!(r#"{{"echo":"p\u00224ss\/w\u00f6rd-of-shop","other":"p\"4ss/w{}rd-of-shop"}}"#, '\u{f6}');
        server.recv().unwrap().respond(tiny_http::Response::from_string(body)).unwrap();
    });
    let f = Fixture::new();
    f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("password", SECRET)], ..Default::default() }).unwrap();
    let ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    let doc = RequestDoc { url: format!("http://127.0.0.1:{port}/"), ..Default::default() };
    let outcome = send(&ctx, &doc, Some("shop"), Some("dev"), Caller::User);
    thread.join().unwrap();
    let record = outcome.record();
    let body: serde_json::Value = serde_json::from_str(record.response_body.as_deref().unwrap()).unwrap();
    for path in ["$.echo", "$.other"] {
        assert_eq!(value_text(&body, path).as_deref(), Some("{{password}}"));
    }
    let copied = markdown_snippet(record);
    assert!(copied.contains("{{password}}") && !copied.contains("4ss"), "{copied}");
}
