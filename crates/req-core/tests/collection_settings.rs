//! `collection.json` and the per-collection environment files on real temp folders.

mod common;

use common::Fixture;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::collection_settings::CollectionSettings;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::workspace_store::TreeNode;

fn path(text: &str) -> ItemPath {
    ItemPath::parse(text).unwrap()
}

#[test]
fn created_once_and_id_survives_a_folder_rename() {
    let f = Fixture::new();
    let first = CollectionSettings::load_or_create(&f.ws, "shop").unwrap();
    assert_eq!(first.id.len(), 32);
    assert!(f.ws.root().join("shop/collection.json").is_file());
    assert_eq!(CollectionSettings::load_or_create(&f.ws, "shop").unwrap(), first);

    let mut changed = first.clone();
    changed.default_environment = Some("dev".into());
    changed.save(&f.ws, "shop").unwrap();
    f.ws.rename(&path("shop"), &path("store")).unwrap();
    assert_eq!(CollectionSettings::load_or_create(&f.ws, "store").unwrap(), changed);
}

#[test]
fn bad_collection_or_file_is_refused_not_replaced() {
    let f = Fixture::new();
    for name in ["ghost", "shop/sub", "..", "environments"] {
        assert!(CollectionSettings::load_or_create(&f.ws, name).is_err(), "{name}");
    }
    let file = f.ws.root().join("shop/collection.json");
    for text in ["{ broken", r#"{"id":"../../evil"}"#] {
        std::fs::write(&file, text).unwrap();
        assert!(CollectionSettings::load_or_create(&f.ws, "shop").is_err(), "{text}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn old_environment_file_loads_and_new_variables_are_secret() {
    let f = Fixture::new();
    let folder = f.ws.root().join("shop/environments");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("old.env.json"), r#"{"variables":[{"key":"a","value":"1"}]}"#).unwrap();
    let store = CollectionEnvironments::open(&f.ws, "shop").unwrap();
    let old = store.load("old").unwrap();
    assert!(!old.variables[0].secret && old.variables[0].enabled && !old.production);
    assert_eq!(old.policy, CallerPolicy::default());
    assert!(EnvVar::new("k", "v").secret);

    let mut prod = Environment { name: "prod".into(), production: true, ..Default::default() };
    prod.policy.chat = Some(Access::Deny);
    store.save(&prod).unwrap();
    assert_eq!(store.load("prod").unwrap(), prod);
    let written = std::fs::read_to_string(folder.join("prod.env.json")).unwrap();
    assert!(!written.contains("deny") && !written.contains("production"), "{written}");
    assert_eq!(store.list().unwrap(), ["old", "prod"]);
}

#[test]
fn caller_policy_defaults_and_overrides() {
    use Access::{Allow, Ask, Deny};
    let callers = [Caller::User, Caller::Chat, Caller::Mcp, Caller::Schedule];
    let policy = CallerPolicy::default();
    assert_eq!(callers.map(|c| policy.access(c, false)), [Allow; 4]);
    assert_eq!(callers.map(|c| policy.access(c, true)), [Ask, Ask, Deny, Deny]);
    let policy = CallerPolicy { mcp: Some(Allow), ..Default::default() };
    assert_eq!(policy.access(Caller::Mcp, true), Allow);
}

/// Only the default became looser: what the user chose stays, and an environment nobody touched follows the default.
#[test]
fn a_saved_choice_for_mcp_outlives_the_new_default() {
    let f = Fixture::new();
    let store = CollectionEnvironments::open(&f.ws, "shop").unwrap();
    for name in ["asks", "untouched"] {
        store.save(&Environment { name: name.into(), ..Default::default() }).unwrap();
    }
    f.trusted("shop").set_environment_policy("asks", false, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }).unwrap();
    let access = |name: &str| {
        let (production, policy) = f.trusted("shop").environment_policy(name);
        policy.access(Caller::Mcp, production)
    };
    assert_eq!((access("asks"), access("untouched")), (Access::Ask, Access::Allow));
    f.trusted("shop").set_environment_policy("untouched", true, CallerPolicy::default()).unwrap();
    assert_eq!(access("untouched"), Access::Deny);
}

#[test]
fn environments_folder_is_hidden_and_protected() {
    let f = Fixture::new();
    let store = CollectionEnvironments::open(&f.ws, "shop").unwrap();
    store.save(&Environment { name: "dev".into(), ..Default::default() }).unwrap();
    let tree = f.ws.tree().unwrap();
    assert!(matches!(&tree[..], [TreeNode::Folder { children, .. }] if children.is_empty()), "{tree:?}");
    assert!(f.ws.delete(&path("shop/environments")).is_err());
    assert!(f.ws.rename(&path("shop/Environments"), &path("shop/x")).is_err());
    assert_eq!(store.list().unwrap(), ["dev"]);
}
