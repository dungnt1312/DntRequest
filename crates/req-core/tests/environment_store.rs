//! Tests of the collection environment files on real temp folders.

mod common;

use common::Fixture;
use req_core::environment_store::{EnvVar, Environment};
use req_core::workspace_store::change_counter;

fn var(key: &str, value: &str, enabled: bool) -> EnvVar {
    EnvVar { secret: false, enabled, ..EnvVar::new(key, value) }
}

fn env(name: &str) -> Environment {
    Environment { name: name.into(), variables: vec![var("base", "http://a.test", true)], ..Default::default() }
}

#[test]
fn environment_roundtrip() {
    let f = Fixture::new();
    let mut original = env("dev");
    original.variables.push(EnvVar { enabled: false, ..EnvVar::new("token", "s3cret") });
    let before = change_counter();
    f.environments("shop").save(&original).unwrap();
    assert!(change_counter() > before);
    assert!(f.ws.root().join("shop/environments/dev.env.json").is_file());
    assert_eq!(f.environments("shop").load("dev").unwrap(), original);
}

#[test]
fn hand_written_file_gets_defaults_and_name_from_file() {
    let f = Fixture::new();
    let folder = f.ws.root().join("shop/environments");
    std::fs::create_dir_all(&folder).unwrap();
    let text = r#"{"name":"other","variables":[{"key":"a","value":"1","future":2}]}"#;
    std::fs::write(folder.join("prod.env.json"), text).unwrap();
    let loaded = f.environments("shop").load("prod").unwrap();
    assert_eq!(loaded.name, "prod");
    assert_eq!(loaded.variables, [var("a", "1", true)]);
}

#[test]
fn vars_skips_disabled() {
    let environment = Environment {
        name: "dev".into(),
        variables: vec![var(" a ", "1", true), var("b", "2", false), var("", "3", true)],
        ..Default::default()
    };
    let vars = environment.vars();
    assert_eq!(vars.len(), 1);
    assert_eq!(vars["a"], "1");
}

#[test]
fn list_is_sorted_and_ignores_other_files() {
    let f = Fixture::new();
    let store = f.environments("shop");
    assert!(store.list().unwrap().is_empty());
    for name in ["prod", "Dev", "local"] {
        store.save(&env(name)).unwrap();
    }
    std::fs::write(f.ws.root().join("shop/environments/readme.txt"), "x").unwrap();
    assert_eq!(store.list().unwrap(), ["Dev", "local", "prod"]);
}

#[test]
fn delete_removes_the_file_and_tolerates_a_missing_one() {
    let f = Fixture::new();
    let store = f.environments("shop");
    store.save(&env("dev")).unwrap();
    let before = change_counter();
    store.delete("dev").unwrap();
    assert!(change_counter() > before);
    assert!(store.list().unwrap().is_empty());
    store.delete("ghost").unwrap();
    assert!(store.load("ghost").unwrap_err().to_string().contains("ghost"));
}

#[test]
fn environment_names_cannot_escape() {
    let f = Fixture::new();
    let store = f.environments("shop");
    for bad in ["", "..", "../x", "a/b", "a\\b", "C:x", "/x"] {
        assert!(store.save(&env(bad)).is_err(), "save {bad:?}");
        assert!(store.load(bad).is_err(), "load {bad:?}");
        assert!(store.delete(bad).is_err(), "delete {bad:?}");
    }
}

#[test]
fn editor_save_keeps_what_others_wrote_meanwhile() {
    let f = Fixture::new();
    let store = f.environments("shop");
    store.save(&env("dev")).unwrap();
    f.trusted("shop").set_environment_policy("dev", true, Default::default()).unwrap();
    let base = store.load("dev").unwrap().variables;
    // Meanwhile an agent adds one variable and changes another.
    store.set_variable("dev", "token", "from-agent-1", None).unwrap();
    store.set_variable("dev", "base", "http://agent.test", Some(false)).unwrap();

    let mut edited = base.clone();
    edited.push(var("mine", "1", true));
    let written = store.save_edits("dev", &base, edited).unwrap();
    assert_eq!(written.iter().map(|v| v.key.as_str()).collect::<Vec<_>>(), ["base", "mine", "token"]);
    let now = store.load("dev").unwrap();
    assert_eq!((now.vars()["base"].as_str(), now.vars()["token"].as_str()), ("http://agent.test", "from-agent-1"));
    assert!(now.production, "an editor save must not change grants");

    // A row the user changed wins, and a row the user removed stays removed.
    let base = now.variables;
    let mut edited = base.clone();
    edited.retain(|v| v.key != "token");
    edited[0].value = "http://user.test".into();
    store.save_edits("dev", &base, edited).unwrap();
    let now = store.load("dev").unwrap();
    assert_eq!(now.vars()["base"], "http://user.test");
    assert!(!now.vars().contains_key("token"));
}
