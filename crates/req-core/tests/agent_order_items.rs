//! `order_items`: a whole folder is put in order by one call, also staged, and taken back.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, details, files, lines, over_mcp};
use common::{Fixture, path, run, run_error};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};

/// Requests a, b, c and the folder deep in `shop`; without an order the folder comes first.
fn shop() -> Fixture {
    let f = Fixture::new();
    let ctx = f.context(Caller::Chat);
    for name in ["a", "b", "c", "deep/x"] {
        run(&ctx, "save_request", json!({"path": format!("shop/{name}"), "request": {"url": "http://a.test"}}));
    }
    f
}

fn names(ws: &Workspace, parent: &str) -> Vec<String> {
    let f = req_core::api_tool_registry::default_registry();
    let fixture = Fixture::new();
    let ctx = req_core::api_tool_registry::ToolContext { workspace: ws.clone(), ..fixture.context(Caller::Chat) };
    let listed = f.run(&ctx, "list_items", &json!({"path": parent})).unwrap();
    listed["items"].as_array().unwrap().iter().map(|item| path(item["path"].as_str().unwrap()).name().to_string()).collect()
}

fn order(parent: &str, names: &[&str]) -> Value {
    json!({"parent": parent, "names": names})
}

#[test]
fn named_ones_come_first_and_the_rest_keeps_its_order() {
    let f = shop();
    assert_eq!(names(&f.ws, "shop"), ["deep", "a", "b", "c"]);
    let done = run(&f.context(Caller::Mcp), "order_items", order("shop", &["C", "a"]));
    assert_eq!(done, json!({"ordered": true, "parent": "shop", "names": ["c", "a", "deep", "b"]}));
    assert_eq!(names(&f.ws, "shop"), ["c", "a", "deep", "b"]);
}

#[test]
fn the_collections_are_ordered_without_a_parent() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    run(&ctx, "create_folder", json!({"path": "zoo"}));
    assert_eq!(run(&ctx, "order_items", json!({"names": ["zoo", "shop"]}))["names"], json!(["zoo", "shop"]));
    assert_eq!(names(&f.ws, ""), ["zoo", "shop"]);
}

#[test]
fn what_is_not_there_is_an_error_and_nothing_changes() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    let before = files(&f);
    let error = run_error(&ctx, "order_items", order("shop", &["c", "lost", "gone"]));
    assert!(error.contains("lost, gone") && error.contains("shop"), "{error}");
    assert!(run_error(&ctx, "order_items", order("shop", &["a", "A"])).contains("twice"));
    assert!(run_error(&ctx, "order_items", order("shop", &[])).contains("names"));
    assert!(run_error(&ctx, "order_items", json!({"parent": "shop", "names": "a"})).contains("names"));
    assert!(run_error(&ctx, "order_items", order("nowhere", &["a"])).contains("nowhere"));
    assert!(run_error(&ctx, "order_items", order("shop/environments", &["dev"])).contains("environment"));
    assert_eq!(files(&f), before);
}

#[test]
fn the_question_lists_the_new_order() {
    let f = shop();
    let told = over_mcp(&f, Access::Ask, || true, "order_items", &order("shop", &["b"]));
    assert!(!told.failed, "{}", told.text);
    assert_eq!(lines(&told.asked[0]), "Orders: shop: b, deep, a, c\n");
    assert!(details(&told.asked[0]).contains("b\ndeep\na\nc\n"));
    assert_eq!(names(&f.ws, "shop"), ["b", "deep", "a", "c"]);
}

#[test]
fn a_yes_is_void_when_an_item_came_meanwhile() {
    let f = shop();
    let ws = f.ws.clone();
    let told = over_mcp(&f, Access::Ask, move || ws.create_folder(&path("shop/new")).is_ok(), "order_items", &order("shop", &["b"]));
    assert!(told.failed && !f.ws.root().join("shop/order.json").exists(), "{}", told.text);
}

#[test]
fn it_is_taken_back_unless_the_user_ordered_again() {
    let f = shop();
    let journal = SharedJournal::default();
    let session = chat(&f, false, &journal);
    session.run("1", "order_items", &order("shop", &["c"])).unwrap();
    // An item that came later is no reason to refuse.
    run(&f.context(Caller::User), "save_request", json!({"path": "shop/later", "request": {"url": "http://a.test"}}));
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty(), "{report:?}");
    assert!(!f.ws.root().join("shop/order.json").exists());

    let journal = SharedJournal::default();
    chat(&f, false, &journal).run("1", "order_items", &order("shop", &["c"])).unwrap();
    run(&f.context(Caller::User), "order_items", order("shop", &["a", "c"]));
    assert_eq!(journal.lock().unwrap().undo_turn(1, &f.ws).skipped.len(), 1);
    assert_eq!(names(&f.ws, "shop")[..2], ["a", "c"]);
}

#[test]
fn a_staged_order_waits_and_brings_the_items_it_names() {
    let f = shop();
    run(&f.context(Caller::User), "order_items", order("shop", &["a", "b", "c", "deep"]));
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("1", "save_request", &json!({"path": "shop/new", "request": {"url": "http://a.test"}})).unwrap();
    session.run("2", "order_items", &order("shop", &["new", "c"])).unwrap();
    assert_eq!(names(&f.ws, "shop"), ["a", "b", "c", "deep"], "only proposed");
    let seen = session.run("3", "list_items", &json!({"path": "shop"})).unwrap();
    assert_eq!((&seen["items"][0]["path"], &seen["items"][1]["path"]), (&json!("shop/new"), &json!("shop/c")));
    let ordering = journal.lock().unwrap().find(1, "2").unwrap().id;
    assert_eq!(journal.lock().unwrap().apply(ordering, &f.ws).unwrap(), ["1", "2"], "the new request comes first");
    assert_eq!(names(&f.ws, "shop"), ["new", "c", "a", "b", "deep"]);
}

#[test]
fn a_discarded_order_changes_nothing() {
    let f = shop();
    let journal = SharedJournal::default();
    chat(&f, true, &journal).run("1", "order_items", &order("shop", &["c"])).unwrap();
    journal.lock().unwrap().discard_all();
    assert_eq!(names(&f.ws, "shop"), ["deep", "a", "b", "c"]);
}
