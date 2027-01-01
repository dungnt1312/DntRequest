//! An agent that rewrites a list of rows keeps the descriptions the user wrote, and is told about a field a row does not have.

mod common;

use common::{Fixture, run, run_error};
use req_core::caller_policy::Caller;
use serde_json::{Value, json};

fn save(f: &Fixture, request: Value) -> Value {
    run(&f.context(Caller::Mcp), "save_request", json!({"path": "shop/list", "request": request}))["request"].clone()
}

fn descriptions(rows: &Value) -> Vec<&str> {
    rows.as_array().unwrap().iter().map(|row| row["description"].as_str().unwrap_or("-")).collect()
}

#[test]
fn a_row_without_a_description_keeps_the_one_it_had() {
    let f = Fixture::new();
    save(&f, json!({"url": "http://a.test/:id", "params": [{"key": "page", "value": "1", "description": "which page"}, {"key": "size", "value": "9", "description": "how many"}],
        "headers": [{"key": "X-Trace", "value": "a", "description": "for support"}], "path_variables": [{"key": "id", "value": "1", "description": "the user"}],
        "body": {"type": "form", "fields": [{"key": "name", "value": "n", "description": "full name"}]}}));
    let saved = save(&f, json!({"params": [{"key": "size", "value": "20"}, {"key": "page", "value": "2", "description": "from 1"}, {"key": "new", "value": ""}],
        "headers": [{"key": "x-trace", "value": "b"}], "path_variables": [{"key": "id", "value": "2"}], "body": {"type": "form", "fields": [{"key": "name", "value": "m"}]}}));
    assert_eq!(descriptions(&saved["params"]), ["how many", "from 1", "-"]);
    assert_eq!(descriptions(&saved["headers"]), ["for support"], "names of headers ignore case");
    assert_eq!(descriptions(&saved["path_variables"]), ["the user"]);
    assert_eq!(descriptions(&saved["body"]["fields"]), ["full name"]);
    // An empty one takes it away, and a row that is gone takes its description along.
    let saved = save(&f, json!({"params": [{"key": "size", "value": "20", "description": ""}]}));
    assert_eq!(descriptions(&saved["params"]), ["-"]);
}

#[test]
fn rows_of_one_name_keep_theirs_in_order() {
    let f = Fixture::new();
    save(&f, json!({"params": [{"key": "tag", "value": "a", "description": "first"}, {"key": "tag", "value": "b", "description": "second"}]}));
    let saved = save(&f, json!({"params": [{"key": "tag", "value": "c"}, {"key": "tag", "value": "d"}, {"key": "tag", "value": "e"}]}));
    assert_eq!(descriptions(&saved["params"]), ["first", "second", "-"]);
}

#[test]
fn parts_and_folder_rows_keep_theirs_too() {
    let f = Fixture::new();
    let parts = |value: &str, described: bool| {
        let mut part = json!({"key": "file", "type": "text", "value": value});
        if described {
            part["description"] = json!("the scan");
        }
        json!({"body": {"type": "multipart", "parts": [part]}})
    };
    save(&f, parts("a", true));
    assert_eq!(descriptions(&save(&f, parts("b", false))["body"]["parts"]), ["the scan"]);

    let ctx = f.context(Caller::Mcp);
    let folder = |settings: Value| run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": settings}))["settings"].clone();
    folder(json!({"headers": [{"key": "X-App", "value": "1", "description": "who asks"}], "variables": [{"key": "region", "value": "eu", "description": "eu or us"}]}));
    let saved = folder(json!({"headers": [{"key": "X-App", "value": "2"}], "variables": [{"key": "region", "value": "us"}]}));
    assert_eq!((descriptions(&saved["headers"]), descriptions(&saved["variables"])), (vec!["who asks"], vec!["eu or us"]));
}

#[test]
fn a_field_a_row_does_not_have_is_refused_by_name() {
    let f = Fixture::new();
    let ctx = f.context(Caller::Mcp);
    for (field, patch) in [
        ("params[1]", json!({"params": [{"key": "a", "value": "1"}, {"key": "b", "value": "2", "note": "x"}]})),
        ("headers[0]", json!({"headers": [{"key": "a", "value": "1", "note": "x"}]})),
        ("path_variables[0]", json!({"url": "http://a.test/:a", "path_variables": [{"key": "a", "value": "1", "note": "x"}]})),
        ("body.fields[0]", json!({"body": {"type": "form", "fields": [{"key": "a", "value": "1", "note": "x"}]}})),
        ("body.parts[0]", json!({"body": {"type": "multipart", "parts": [{"key": "a", "type": "text", "value": "1", "note": "x"}]}})),
    ] {
        let error = run_error(&ctx, "save_request", json!({"path": "shop/list", "request": patch}));
        assert!(error.contains(field) && error.contains("\"note\"") && error.contains("description"), "{error}");
    }
    let error = run_error(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "a", "value": "1", "note": "x"}]}}));
    assert!(error.contains("variables[0]") && error.contains("\"note\""), "{error}");
    assert!(!f.ws.root().join("shop/list.req.json").exists());
}

#[test]
fn settings_that_do_not_name_stream_leave_it_on() {
    let f = Fixture::new();
    assert_eq!(save(&f, json!({"settings": {"stream": true, "timeout_seconds": 5}}))["settings"]["stream"], true);
    let saved = save(&f, json!({"settings": {"follow_redirects": false}}));
    assert_eq!((&saved["settings"]["stream"], &saved["settings"]["timeout_seconds"]), (&json!(true), &Value::Null), "only this one is kept");
    assert!(save(&f, json!({"settings": {"stream": false}}))["settings"].get("stream").is_none());
}
