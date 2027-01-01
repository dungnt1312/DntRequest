//! GraphQL bodies: what is sent, that secrets stay names everywhere else, and the schema outline.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::caller_policy::Caller;
use req_core::graphql_schema::{fetch_schema, read_schema};
use req_core::item_path::ItemPath;
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::workspace_trash::{list_trash, move_to_trash, restore};
use serde_json::{Value, json};
use std::sync::Arc;

fn graphql(url: &str, query: &str, variables: &str) -> RequestDoc {
    RequestDoc { method: "POST".into(), url: url.into(), body: RequestBody::Graphql { query: query.into(), variables: variables.into(), operation_name: "Q".into() }, ..Default::default() }
}

fn server(answer: Value) -> (String, u16, common::Seen) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let seen = common::Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = std::io::Read::read_to_string(request.as_reader(), &mut body);
            log.lock().unwrap().push(body);
            let _ = request.respond(tiny_http::Response::from_string(answer.to_string()));
        }
    });
    (format!("http://127.0.0.1:{port}"), port, seen)
}

fn context(fixture: &Fixture) -> SendContext {
    SendContext::new(fixture.ws.clone(), Arc::new(|_| true))
}

#[test]
fn the_query_is_sent_as_json_and_recorded_with_names() {
    let fixture = Fixture::new();
    let (base, port, seen) = server(json!({"data": {}}));
    fixture.shop_dev(&base, port);
    let doc = graphql("{{base}}", "query Q($t: String) {\n  me(note: \"a\") { id }\n}", "{\"t\": \"{{token}}\", \"n\": 1}");
    let outcome = send_saved(&context(&fixture), &path("shop/q"), &doc, Some("dev"), Caller::User);
    let SendOutcome::Sent { record, .. } = outcome else { panic!("{outcome:?}") };
    let sent: Value = serde_json::from_str(&seen.lock().unwrap()[0]).unwrap();
    assert_eq!(sent, json!({"query": "query Q($t: String) {\n  me(note: \"a\") { id }\n}", "operationName": "Q", "variables": {"t": TOKEN, "n": 1}}));
    let shown = record.request_body.clone().unwrap();
    assert!(shown.contains("{{token}}") && !format!("{record:?}").contains(TOKEN), "{shown}");
}

#[test]
fn a_secret_that_is_no_json_text_is_still_shown_by_name() {
    let fixture = Fixture::new();
    let (base, port, seen) = server(json!({}));
    fixture.shop_dev(&base, port);
    let store = fixture.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(req_core::environment_store::EnvVar::new("pin", "48213"));
    store.save(&dev).unwrap();
    let doc = graphql("{{base}}", "query Q { a }", "{\"pin\": {{pin}}}");
    let SendOutcome::Sent { record, .. } = send_saved(&context(&fixture), &path("shop/q"), &doc, Some("dev"), Caller::User) else { panic!() };
    assert!(seen.lock().unwrap()[0].contains("\"variables\":{\"pin\": 48213}"));
    assert!(record.request_body.as_ref().unwrap().contains("{\"pin\": {{pin}}}"), "{:?}", record.request_body);
}

#[test]
fn wrong_variables_and_methods_are_refused_without_quoting_them() {
    let fixture = Fixture::new();
    let (base, port, seen) = server(json!({}));
    fixture.shop_dev(&base, port);
    for (doc, part) in [
        (graphql("{{base}}", "{ a }", "\"{{token}}\""), "not valid once its secret variables are filled in"),
        (graphql("{{base}}", "{ a }", "{\"a\": "), "not a JSON object"),
        (RequestDoc { method: "GET".into(), ..graphql("{{base}}", "{ a }", "") }, "needs the method POST"),
    ] {
        let SendOutcome::Failed { error, .. } = send_saved(&context(&fixture), &path("shop/q"), &doc, Some("dev"), Caller::User) else { panic!("{part}") };
        assert!(error.contains(part) && !error.contains(TOKEN), "{error}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

fn schema_answer() -> Value {
    let named = |kind: &str, name: &str| json!({"kind": kind, "name": name});
    json!({"data": {"__schema": {"queryType": {"name": "Root"}, "mutationType": null, "types": [
        {"kind": "OBJECT", "name": "User", "fields": [{"name": "id", "args": [], "type": {"kind": "NON_NULL", "ofType": named("SCALAR", "ID")}}, {"name": TOKEN, "args": [], "type": named("SCALAR", "Int")}]},
        {"kind": "OBJECT", "name": "Root", "fields": [{"name": "users", "args": [{"name": "role", "type": named("ENUM", "Role")}], "type": {"kind": "LIST", "ofType": {"kind": "NON_NULL", "ofType": named("OBJECT", "User")}}}]},
        {"kind": "ENUM", "name": "Role", "enumValues": [{"name": "ADMIN"}, {"name": "GUEST"}]},
        {"kind": "SCALAR", "name": "ID"}, {"kind": "OBJECT", "name": "__Type"}
    ]}}})
}

#[test]
fn the_schema_is_fetched_as_an_outline_and_follows_its_request() {
    let fixture = Fixture::new();
    let (base, port, seen) = server(schema_answer());
    fixture.shop_dev(&base, port);
    let doc = RequestDoc { method: "GET".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], ..graphql("{{base}}", "{ a }", "") };
    fixture.ws.write_request(&path("shop/q"), &doc).unwrap();
    let schema = fetch_schema(&context(&fixture), Some(&path("shop/q")), Some("dev"), &doc).unwrap();
    assert!(seen.lock().unwrap()[0].contains("__schema"));
    let lines: Vec<(&str, &str, String)> = schema.types.iter().map(|t| (t.name.as_str(), t.kind.as_str(), t.fields.join(" | "))).collect();
    assert_eq!(lines, [("Root", "query", "users(role: Role): [User!]".into()), ("Role", "enum", "ADMIN | GUEST".into()), ("User", "object", "id: ID! | {{token}}: Int".into())]);

    let has = |item: &ItemPath| read_schema(&fixture.ws, item).as_ref() == Some(&schema);
    assert!(has(&path("shop/q")));
    assert_eq!(fixture.ws.request_paths().unwrap(), [path("shop/q")], "the schema is no item of the tree");
    fixture.ws.rename(&path("shop/q"), &path("shop/r")).unwrap();
    assert!(has(&path("shop/r")) && !has(&path("shop/q")));
    move_to_trash(&fixture.ws, &path("shop/r")).unwrap();
    assert!(!has(&path("shop/r")));
    let back = restore(&fixture.ws, &list_trash(&fixture.ws).unwrap()[0]).unwrap();
    assert!(has(&back));
    fixture.ws.delete(&back).unwrap();
    assert!(!has(&back) && !fixture.ws.root().join("shop/r.graphql.json").exists());
}

#[test]
fn the_guard_applies_to_the_schema_too() {
    let fixture = Fixture::new();
    let (base, _, seen) = server(schema_answer());
    // Allowed is another port only.
    fixture.shop_dev(&base, 1);
    let doc = RequestDoc { headers: vec![KeyValue::new("X-Key", "{{token}}")], ..graphql("{{base}}", "{ a }", "") };
    let error = fetch_schema(&context(&fixture), Some(&path("shop/q")), Some("dev"), &doc).unwrap_err().to_string();
    assert!(!error.contains(TOKEN) && seen.lock().unwrap().is_empty(), "{error}");

    let (refusing, ..) = server(json!({"errors": [{"message": "introspection is off"}]}));
    let error = fetch_schema(&context(&fixture), None, None, &graphql(&refusing, "{ a }", "")).unwrap_err().to_string();
    assert!(error.contains("introspection is off"), "{error}");
}
