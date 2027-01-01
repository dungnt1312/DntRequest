//! Saved examples in a real workspace: masked on disk and through the tools, hidden from the tree,
//! and carried along by rename, trash and restore.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run, run_error};
use req_core::caller_policy::Caller;
use req_core::http_request_sender::ResponseData;
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::response_examples_store::{delete_example, list_examples, read_example, save_example};
use req_core::workspace_store::TreeNode;
use req_core::workspace_trash::{move_to_trash, restore};
use serde_json::json;

fn response() -> ResponseData {
    ResponseData {
        status: 201,
        status_text: "Created".into(),
        headers: vec![("x-echo".into(), TOKEN.into()), ("set-cookie".into(), "sid=session-value-1; Path=/".into())],
        body: format!("{{\"token\":\"{TOKEN}\"}}").into_bytes(),
        ..Default::default()
    }
}

fn doc() -> RequestDoc {
    RequestDoc { url: "{{base}}/x".into(), headers: vec![KeyValue::new("X-Pasted", TOKEN)], auth: AuthConfig::Bearer { token: "{{token}}".into() }, ..Default::default() }
}

fn saved() -> Fixture {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    f.ws.write_request(&path("shop/login"), &doc()).unwrap();
    save_example(&f.ws, &path("shop/login"), "created", &doc(), &response()).unwrap();
    f
}

fn tree_names(f: &Fixture) -> usize {
    match &f.ws.tree().unwrap()[0] {
        TreeNode::Folder { children, .. } => children.len(),
        TreeNode::Request { .. } => panic!("shop is a folder"),
    }
}

#[test]
fn examples_are_masked_on_disk_and_listed() {
    let f = saved();
    let file = f.file("shop/login.examples/created.json");
    assert!(!file.contains(TOKEN) && !file.contains("session-value-1"), "{file}");
    assert!(file.contains("{{token}}") && file.contains("sid=<redacted>; Path=/"), "{file}");
    assert_eq!(list_examples(&f.ws, &path("shop/login")).unwrap(), ["created"]);
    assert_eq!(tree_names(&f), 1, "the examples folder is not an item");
    for bad in ["../x", "a/b", ""] {
        assert!(save_example(&f.ws, &path("shop/login"), bad, &doc(), &response()).is_err(), "{bad}");
    }
    assert!(save_example(&f.ws, &path("shop/nothing"), "x", &doc(), &response()).is_err());
}

#[test]
fn tools_read_masked_even_when_the_file_was_edited() {
    let f = saved();
    let ctx = f.context(Caller::Mcp);
    assert_eq!(run(&ctx, "list_response_examples", json!({"path": "shop/login"})), json!({"examples": [{"label": "created", "status": 201, "status_text": "Created", "note": ""}]}));
    let file = f.ws.root().join("shop/login.examples/created.json");
    std::fs::write(&file, f.file("shop/login.examples/created.json").replace("{{token}}", TOKEN)).unwrap();
    let read = run(&ctx, "read_response_example", json!({"path": "shop/login", "label": "created"})).to_string();
    assert!(!read.contains(TOKEN) && read.contains("{{token}}"), "{read}");
    assert!(run_error(&ctx, "read_response_example", json!({"path": "shop/login", "label": "nope"})).contains("no example"));
}

#[test]
fn examples_follow_the_request() {
    let f = saved();
    f.ws.rename(&path("shop/login"), &path("shop/sign in")).unwrap();
    assert_eq!(list_examples(&f.ws, &path("shop/sign in")).unwrap(), ["created"]);
    let entry = move_to_trash(&f.ws, &path("shop/sign in")).unwrap();
    assert!(!f.ws.root().join("shop/sign in.examples").exists());
    restore(&f.ws, &entry).unwrap();
    assert_eq!(read_example(&f.ws, &path("shop/sign in"), "created").unwrap().response.status, 201);
    f.ws.delete(&path("shop/sign in")).unwrap();
    assert!(!f.ws.root().join("shop/sign in.examples").exists());

    f.ws.write_request(&path("shop/login"), &doc()).unwrap();
    save_example(&f.ws, &path("shop/login"), "one", &doc(), &response()).unwrap();
    delete_example(&f.ws, &path("shop/login"), "one").unwrap();
    assert!(!f.ws.root().join("shop/login.examples").exists());
}
