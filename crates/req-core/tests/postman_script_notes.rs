//! Scripts of a Postman collection are kept to be read and rewritten by the user. They never run.

mod common;
mod hook_common;

use common::{Fixture, path, run, run_error};
use hook_common::shop;
use req_core::caller_policy::Caller;
use req_core::hook_chain::hooks_of_request;
use req_core::postman_collection_export::export_postman_v21;
use req_core::postman_collection_import::import_postman_v21;
use req_core::send_gateway::{SendOutcome, send_saved};
use serde_json::{Value, json};

fn event(listen: &str, script: Value) -> Value {
    json!({"listen": listen, "script": {"type": "text/javascript", "exec": script}})
}

fn collection(base: &str) -> Value {
    json!({
        "info": {"name": "Pets", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "event": [event("prerequest", json!(["// collection", "pm.request.headers.add({key: 'X-Postman', value: '1'});"]))],
        "item": [{
            "name": "Store",
            "event": [event("test", json!("pm.test('folder', () => {});"))],
            "item": [{
                "name": "list",
                "request": {"method": "GET", "url": format!("{base}/list")},
                "event": [event("prerequest", json!(["throw new Error('it ran');"])), event("test", json!(["console.log('a');"])), event("test", json!(["console.log('b');"]))]
            }]
        }, {"name": "plain", "request": {"method": "GET", "url": format!("{base}/plain")}, "event": [event("test", json!(["", "  "]))]}]
    })
}

#[test]
fn postman_scripts_never_run() {
    let shop = shop();
    let summary = import_postman_v21(&collection(&shop.base), &shop.f.ws).unwrap();
    assert_eq!((summary.collection.as_str(), summary.requests), ("Pets", 2));
    let request = path("Pets/Store/list");
    let doc = shop.f.ws.read_request(&request).unwrap();
    // Nothing to run, and nothing to approve.
    let chain = hooks_of_request(&shop.f.ws, &request, &doc).unwrap();
    assert!(chain.before.is_empty() && chain.after.is_empty() && chain.waiting.is_empty(), "{chain:?}");
    let outcome = send_saved(&shop.ctx, &request, &doc, None, Caller::User);
    assert!(matches!(outcome, SendOutcome::Sent { .. }) && outcome.record().hooks.is_empty());
    assert!(shop.got()[0].starts_with("/list\n") && !shop.got()[0].to_lowercase().contains("x-postman"));
}

#[test]
fn scripts_of_all_levels_are_kept_as_notes() {
    let f = Fixture::new();
    import_postman_v21(&collection("http://127.0.0.1:1"), &f.ws).unwrap();
    let folder = |at: &str| f.ws.read_folder_settings(&path(at)).unwrap().hooks;
    let (root, store) = (folder("Pets"), folder("Pets/Store"));
    assert_eq!(root.imported.before, "// collection\npm.request.headers.add({key: 'X-Postman', value: '1'});");
    assert_eq!((store.imported.before.as_str(), store.imported.after.as_str()), ("", "pm.test('folder', () => {});"));
    let list = f.ws.read_request(&path("Pets/Store/list")).unwrap().hooks;
    assert_eq!((list.imported.before.as_str(), list.imported.after.as_str()), ("throw new Error('it ran');", "console.log('a');\n\nconsole.log('b');"));
    assert!([&root, &store, &list].iter().all(|hooks| hooks.is_empty()), "they are no hooks");
    assert!(!f.file("Pets/plain.req.json").contains("hooks"), "blank text is no script");

    // An agent learns that they are there. It can neither read, change nor remove them, and what it writes stands beside them.
    let ctx = f.context(Caller::Chat);
    let read = run(&ctx, "read_request", json!({"path": "Pets/Store/list"}));
    assert_eq!(read["request"]["hooks"]["imported"]["before"], "(imported script, 1 line, not run. Only the user can read it, in the app)");
    assert!(!read.to_string().contains("it ran"), "it may hold a password");
    assert_eq!(read["hooks"], json!([]));
    run_error(&ctx, "save_request", json!({"path": "Pets/Store/list", "request": {"hooks": {"imported": {}}}}));
    run(&ctx, "save_request", json!({"path": "Pets/Store/list", "request": {"hooks": {"before": "a()"}}}));
    let changed = f.ws.read_request(&path("Pets/Store/list")).unwrap().hooks;
    assert!(changed.before == "a()" && changed.imported == list.imported);
}

#[test]
fn the_summary_warns_about_scripts() {
    let f = Fixture::new();
    let summary = import_postman_v21(&collection("http://127.0.0.1:1"), &f.ws).unwrap();
    let line = &summary.skipped[0];
    assert!(line.starts_with("5 scripts were kept as notes") && line.contains("They do not run") && line.contains("Imported scripts may contain passwords or keys."), "{line}");
    // Nothing is said when there are none.
    let mut plain = collection("http://127.0.0.1:1");
    plain["event"] = Value::Null;
    plain["item"].as_array_mut().unwrap().remove(0);
    assert!(import_postman_v21(&plain, &f.ws).unwrap().skipped.is_empty());

    let mut long = plain;
    long["item"][0]["event"] = json!([event("prerequest", json!("中".repeat(40_000)))]);
    let summary = import_postman_v21(&long, &f.ws).unwrap();
    assert!(summary.skipped.iter().any(|line| line.contains("plain: a script is longer than 64 KB and was cut")), "{:?}", summary.skipped);
    let kept = f.ws.read_request(&path(&format!("{}/plain", summary.collection))).unwrap().hooks.imported.before;
    assert!(kept.len() <= 64 * 1024 && kept.starts_with("中中"));
}

#[test]
fn export_names_what_it_leaves_out() {
    let shop = shop();
    shop.write_folder("shop", "secretly();", "");
    shop.write(&hook_common::request("a()", ""));
    import_postman_v21(&collection(&shop.base), &shop.f.ws).unwrap();
    let export = export_postman_v21(&shop.f.ws, "shop", None).unwrap();
    for note in ["shop: its hooks are not part of the file", "shop/auth/orders: its hooks are not part of the file"] {
        assert!(export.notes.iter().any(|line| line == note), "{note}: {:?}", export.notes);
    }
    assert!(!export.json.to_string().contains("secretly") && !export.json.to_string().contains("event"));
    let export = export_postman_v21(&shop.f.ws, "Pets", None).unwrap();
    for item in ["Pets", "Pets/Store", "Pets/Store/list"] {
        assert!(export.notes.contains(&format!("{item}: its imported scripts are not part of the file")), "{item}: {:?}", export.notes);
    }
}
