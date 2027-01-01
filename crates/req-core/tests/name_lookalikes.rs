//! Names that only look like, or that Windows resolves to, another collection, environment or
//! reserved folder: they must never borrow its secrets, policy or schedule permission.

mod common;

use common::{Fixture, TOKEN, path, run, run_error};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::dashboard_panel_store::{Panel, PanelRef, save_panel};
use req_core::environment_store::{EnvVar, Environment};
use req_core::request_model::RequestDoc;
use req_core::trusted_collection_store::TrustedCollection;
use serde_json::json;

/// U+212A KELVIN SIGN lower-cases to an ASCII `k`, but is another file name on NTFS.
const KELVIN: &str = "stoc\u{212a}";

/// Collection `stock` with a guarded `prod`, and the look-alike with an open one.
fn stock() -> Fixture {
    let f = Fixture::new();
    std::fs::create_dir_all(f.ws.root().join("stock")).unwrap();
    let policy = CallerPolicy { chat: Some(Access::Deny), ..Default::default() };
    f.environments("stock").save(&Environment { name: "prod".into(), variables: vec![EnvVar::new("token", TOKEN)], production: true, policy }).unwrap();
    f.ws.write_request(&path("stock/orders"), &RequestDoc { url: "http://a.test/".into(), ..Default::default() }).unwrap();
    let chat = f.context(Caller::Chat);
    run(&chat, "create_folder", json!({"path": KELVIN}));
    run(&chat, "set_environment_variable", json!({"collection": KELVIN, "environment": "prod", "key": "x", "value": "1", "secret": false}));
    f
}

#[test]
fn a_panel_cannot_name_a_request_of_a_lookalike_collection() {
    let f = stock();
    let args = json!({"collection": KELVIN, "name": "p", "request": "stock/orders", "environment": "prod", "refresh_minutes": 1, "extract": {"value": "$.n"}});
    let error = run_error(&f.context(Caller::Chat), "save_dashboard_panel", args);
    assert!(error.contains("own collection"), "{error}");
    let panel = Panel { title: "p".into(), request: "stock/orders".into(), ..Default::default() };
    assert!(save_panel(&f.ws, &PanelRef::new(KELVIN, "p").unwrap(), &panel).is_err());
}

#[test]
fn a_lookalike_folder_with_a_copied_id_gets_an_empty_store() {
    let f = stock();
    let id = f.trusted("stock").id().to_string();
    std::fs::copy(f.ws.root().join("stock/collection.json"), f.ws.root().join(KELVIN).join("collection.json")).unwrap();
    let twin = TrustedCollection::open(&f.ws, KELVIN).unwrap();
    assert_ne!(twin.id(), id);
    assert!(!f.environments(KELVIN).load("prod").unwrap().vars().contains_key("token"));
    assert_eq!(f.environments("stock").load("prod").unwrap().vars()["token"], TOKEN);
}

#[test]
fn ascii_case_still_finds_the_same_collection_and_environment() {
    let f = stock();
    assert_eq!(f.trusted("STOCK").id(), f.trusted("stock").id());
    let env = f.environments("Stock").load("PROD").unwrap();
    assert_eq!((env.name.as_str(), env.production, env.vars()["token"].as_str()), ("prod", true, TOKEN));
}

/// Windows opens `\u{c9}.env.json` as `\u{e9}.env.json`; the policy must come with it or not at all.
#[test]
fn another_spelling_of_an_accented_environment_does_not_drop_its_policy() {
    let f = Fixture::new();
    let policy = CallerPolicy { chat: Some(Access::Deny), ..Default::default() };
    let variables = vec![EnvVar::new("token", TOKEN)];
    f.environments("shop").save(&Environment { name: "\u{e9}tage".into(), variables: variables.clone(), production: true, policy }).unwrap();
    let store = f.environments("shop");
    if let Ok(env) = store.load("\u{c9}tage") {
        assert!(env.production && env.policy == policy, "opened without its policy");
    }
    // Nor may a save under the other spelling start a second, open entry over the same file.
    let _ = store.save(&Environment { name: "\u{c9}tage".into(), ..Default::default() });
    let env = store.load("\u{e9}tage").unwrap();
    assert!(env.production && env.vars()["token"] == TOKEN);
    store.rename("\u{e9}tage", "\u{c9}tage").unwrap();
    let env = store.load("\u{c9}tage").unwrap();
    assert!(env.production && env.vars()["token"] == TOKEN);
}

#[test]
fn an_accented_collection_keeps_its_store_through_a_case_rename() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    f.ws.rename(&path("shop"), &path("\u{111}\u{1eb7}t")).unwrap();
    f.ws.rename(&path("\u{111}\u{1eb7}t"), &path("\u{110}\u{1eb7}t")).unwrap();
    assert_eq!(f.environments("\u{110}\u{1eb7}t").load("dev").unwrap().vars()["token"], TOKEN);
}

/// The review asked whether NTFS upcases dotless i (U+0131) and long s (U+017F) to ASCII, which
/// would let these names reach the reserved folders past `ensure_item_path`. It does not.
#[test]
fn unicode_spellings_do_not_reach_reserved_folders() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    std::fs::create_dir_all(f.ws.root().join("shop/dashboards")).unwrap();
    std::fs::write(f.ws.root().join("shop/dashboards/checks.json"), "{}").unwrap();
    let chat = f.context(Caller::Chat);
    for name in ["env\u{131}ronments", "environment\u{17f}", "da\u{17f}hboards"] {
        assert!(!f.ws.root().join("shop").join(name).exists(), "{name:?} opens a reserved folder");
        let item = format!("shop/{name}");
        run(&chat, "create_folder", json!({"path": item}));
        run(&chat, "delete_item", json!({"path": item}));
    }
    assert!(f.ws.root().join("shop/environments/dev.env.json").is_file());
    assert!(f.ws.root().join("shop/dashboards/checks.json").is_file());
}
