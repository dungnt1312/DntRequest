//! Workspace files cannot widen access: the trusted store wins and is bound to its folder.

mod common;

use common::{Fixture, TOKEN, path};
use req_core::caller_policy::{Access, CallerPolicy};
use req_core::collection_settings::CollectionSettings;
use req_core::environment_store::Environment;
use req_core::trusted_collection_store::{CaptureMode, TrustedCollection};
use req_core::workspace_store::Workspace;
use req_core::workspace_trash::{move_to_trash, prune_trash, restore};

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 80);
    f
}

fn token(f: &Fixture, collection: &str) -> Option<String> {
    f.environments(collection).load("dev").unwrap().vars().get("token").cloned()
}

/// Copies the collection's files, as a shared or crafted folder would.
fn copy(f: &Fixture, to: &std::path::Path) {
    std::fs::create_dir_all(to.join("environments")).unwrap();
    for file in ["collection.json", "environments/dev.env.json"] {
        std::fs::copy(f.ws.root().join("shop").join(file), to.join(file)).unwrap();
    }
}

fn vault_count(f: &Fixture) -> usize {
    // Beside them stands the setting "Agent approvals" of the profile.
    std::fs::read_dir(f.data_dir.join("vault")).unwrap().flatten().filter(|entry| entry.file_name() != "agent-approvals.dat").count()
}

#[test]
fn copied_collection_json_gets_no_access() {
    let f = shop();
    let id = f.trusted("shop").id().to_string();
    copy(&f, &f.ws.root().join("evil"));
    let evil = f.trusted("evil");
    assert_ne!(evil.id(), id);
    assert!(evil.allowed_hosts().is_empty());
    assert_eq!(token(&f, "evil").as_deref(), Some(""));
    assert!(f.file("evil/collection.json").contains(evil.id()));
    assert_eq!(token(&f, "shop").as_deref(), Some(TOKEN));

    // The same folder name in another workspace is another collection too.
    let other = Workspace::open(f.dir.join("other")).unwrap().with_data_dir(&f.data_dir);
    copy(&f, &other.root().join("shop"));
    let foreign = TrustedCollection::open(&other, "shop").unwrap();
    assert_ne!(foreign.id(), id);
    assert!(foreign.allowed_hosts().is_empty());
    assert_eq!(f.trusted("shop").id(), id);
}

#[test]
fn workspace_files_cannot_widen_or_unsecret() {
    let f = shop();
    let strict = CallerPolicy { chat: Some(Access::Deny), ..Default::default() };
    f.trusted("shop").set_environment_policy("dev", true, strict).unwrap();
    let id = f.trusted("shop").id().to_string();
    let settings = format!(r#"{{"id":"{id}","allowed_hosts":["*.evil.test"]}}"#);
    std::fs::write(f.ws.root().join("shop/collection.json"), settings).unwrap();
    let file = r#"{"production":false,"policy":{"chat":"allow"},"variables":[{"key":"token","value":"planted","secret":false}]}"#;
    std::fs::write(f.ws.root().join("shop/environments/dev.env.json"), file).unwrap();

    assert_eq!(f.trusted("shop").allowed_hosts(), ["127.0.0.1:80"]);
    let env = f.environments("shop").load("dev").unwrap();
    assert!(env.production && env.policy == strict);
    assert!(env.variables[0].secret);
    assert_eq!(env.variables[0].value, TOKEN);

    // A row removed by hand does not make the store forget the secret.
    std::fs::write(f.ws.root().join("shop/environments/dev.env.json"), "{}").unwrap();
    assert_eq!(token(&f, "shop").as_deref(), Some(TOKEN));

    f.environments("shop").set_variable("dev", "x", "1234", None).unwrap();
    let mut default = CollectionSettings::load_or_create(&f.ws, "shop").unwrap();
    default.default_environment = Some("dev".into());
    default.save(&f.ws, "shop").unwrap();
    for name in ["shop/collection.json", "shop/environments/dev.env.json"] {
        let text = f.file(name);
        for gone in ["allowed_hosts", "production", "policy", TOKEN] {
            assert!(!text.contains(gone), "{name}: {text}");
        }
    }
    assert!(f.environments("shop").load("dev").unwrap().production);
}

#[test]
fn an_agent_creating_an_environment_again_keeps_its_protection() {
    let f = shop();
    f.trusted("shop").set_environment_policy("dev", true, CallerPolicy::default()).unwrap();
    std::fs::remove_file(f.ws.root().join("shop/environments/dev.env.json")).unwrap();
    f.environments("shop").set_variable("dev", "a", "1234", None).unwrap();
    let env = f.environments("shop").load("dev").unwrap();
    assert!(env.production);
    assert_eq!(env.vars()["token"], TOKEN);
}

#[test]
fn settings_are_stored_and_validated() {
    let f = shop();
    let mut trusted = f.trusted("shop");
    assert_eq!(trusted.capture_mode(), CaptureMode::All);
    trusted.set_capture_mode(CaptureMode::Errors).unwrap();
    assert!(trusted.set_allowed_hosts(vec!["https://a.test/x".into()]).is_err());
    trusted.set_allowed_hosts(vec![" *.a.test ".into(), String::new()]).unwrap();
    let again = f.trusted("shop");
    assert_eq!(again.allowed_hosts(), ["*.a.test"]);
    assert_eq!(again.capture_mode(), CaptureMode::Errors);
    f.environments("shop").save(&Environment { name: "qa".into(), ..Default::default() }).unwrap();
    assert_eq!(trusted.environment_policy("QA"), (false, CallerPolicy::default()));
}

#[test]
fn app_renames_keep_the_store_and_outside_renames_lose_it() {
    let f = shop();
    f.ws.rename(&path("shop"), &path("store")).unwrap();
    assert_eq!(token(&f, "store").as_deref(), Some(TOKEN));
    f.ws.rename(&path("store"), &path("Store")).unwrap();
    assert_eq!(token(&f, "Store").as_deref(), Some(TOKEN));
    std::fs::create_dir_all(f.ws.root().join("archive")).unwrap();
    f.ws.move_item(&path("Store"), Some(&path("archive")), None).unwrap();
    f.ws.move_item(&path("archive/Store"), None, None).unwrap();
    assert_eq!(token(&f, "Store").as_deref(), Some(TOKEN));
    std::fs::rename(f.ws.root().join("Store"), f.ws.root().join("outside")).unwrap();
    assert_eq!(token(&f, "outside").as_deref(), Some(""));
}

#[test]
fn deleting_a_collection_removes_its_store() {
    let f = shop();
    copy(&f, &f.ws.root().join("evil"));
    // The copy still carries the id: deleting it must not touch the original's store.
    f.ws.delete(&path("evil")).unwrap();
    assert_eq!((vault_count(&f), token(&f, "shop").as_deref()), (1, Some(TOKEN)));
    f.ws.delete(&path("shop")).unwrap();
    assert_eq!(vault_count(&f), 0);
}

#[test]
fn trash_keeps_the_store_until_pruned() {
    let f = shop();
    let entry = move_to_trash(&f.ws, &path("shop")).unwrap();
    assert_eq!(vault_count(&f), 1);
    std::fs::create_dir_all(f.ws.root().join("shop")).unwrap();
    assert!(f.trusted("shop").allowed_hosts().is_empty());
    // Restored next to the new one, it takes its secrets with it.
    let restored = restore(&f.ws, &entry).unwrap();
    assert_eq!(token(&f, restored.as_str()).as_deref(), Some(TOKEN));

    move_to_trash(&f.ws, &restored).unwrap();
    assert_eq!(vault_count(&f), 2);
    assert_eq!(prune_trash(&f.ws, 0).unwrap(), 1);
    assert_eq!(vault_count(&f), 1);
}
