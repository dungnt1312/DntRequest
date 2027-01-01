//! Moving the old workspace-level environments into the collections.

mod common;

use common::{Fixture, TOKEN, contains};
use req_core::caller_policy::{Access, CallerPolicy};
use req_core::environment_migration::{MigrationReport, migrate_workspace_environments};
use req_core::environment_store::{EnvVar, Environment};
use std::path::Path;

fn old_environment() -> Environment {
    let variables = vec![
        EnvVar { secret: false, ..EnvVar::new("base", "http://a.test") },
        EnvVar::new("token", TOKEN),
        EnvVar { enabled: false, ..EnvVar::new("unused", "") },
    ];
    let policy = CallerPolicy { mcp: Some(Access::Allow), chat: Some(Access::Deny), ..Default::default() };
    Environment { name: "Dev".into(), variables, production: true, policy }
}

/// A file of the old workspace-level layout, secrets in plain text.
fn write_old(f: &Fixture, environment: &Environment) {
    let folder = f.ws.root().join("environments");
    std::fs::create_dir_all(&folder).unwrap();
    let text = serde_json::to_string(environment).unwrap();
    std::fs::write(folder.join(format!("{}.env.json", environment.name)), text).unwrap();
}

fn workspace_holds(dir: &Path, needle: &str) -> bool {
    std::fs::read_dir(dir).unwrap().flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() { workspace_holds(&path, needle) } else { contains(&std::fs::read(&path).unwrap(), needle) }
    })
}

#[test]
fn moves_into_every_empty_collection_once() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.ws.root().join("blog")).unwrap();
    std::fs::create_dir_all(f.ws.root().join("own")).unwrap();
    f.environments("own").set_variable("mine", "a", "1234", None).unwrap();
    write_old(&f, &old_environment());

    let report = migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
    assert_eq!((report.environments.as_slice(), report.skipped.as_slice()), (&["Dev".to_string()][..], &["own".to_string()][..]));
    assert_eq!(report.collections, ["blog", "shop"]);
    assert!(!f.ws.root().join("environments").exists());
    assert!(!workspace_holds(f.ws.root(), TOKEN));
    for collection in ["shop", "blog"] {
        let env = f.environments(collection).load("Dev").unwrap();
        assert_eq!(env.variables, old_environment().variables);
        assert!(env.production);
        // A workspace file may tighten a policy, never widen it.
        assert_eq!(env.policy, CallerPolicy { chat: Some(Access::Deny), ..Default::default() });
    }
    assert_eq!(f.environments("own").list().unwrap(), ["mine"]);
    assert_eq!(migrate_workspace_environments(&f.ws, &f.data_dir).unwrap(), MigrationReport::default());
}

#[test]
fn an_interrupted_run_is_completed() {
    let f = Fixture::new();
    let first = old_environment();
    let second = Environment { name: "qa".into(), variables: vec![EnvVar::new("key", "qa-secret-1")], ..Default::default() };
    write_old(&f, &first);
    migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
    // As if the first run had stopped after one of two environments.
    write_old(&f, &first);
    write_old(&f, &second);
    let report = migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
    assert_eq!(report.collections, ["shop"]);
    assert_eq!(f.environments("shop").load("qa").unwrap().vars()["key"], "qa-secret-1");
}

#[test]
fn old_files_stay_when_nobody_can_take_them() {
    let f = Fixture::new();
    f.environments("shop").set_variable("mine", "a", "1234", None).unwrap();
    write_old(&f, &old_environment());
    let report = migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
    assert!(report.environments.is_empty() && report.collections.is_empty());
    std::fs::remove_dir_all(f.ws.root().join("shop")).unwrap();
    migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
    assert!(f.ws.root().join("environments/Dev.env.json").is_file());
}

/// Deleting the environment files and dropping an old-style one must not reset what the user set.
#[test]
fn an_environment_the_store_already_knows_keeps_everything() {
    let f = Fixture::new();
    let strict = CallerPolicy { mcp: Some(Access::Deny), chat: Some(Access::Ask), ..Default::default() };
    let trusted = Environment { name: "prod".into(), variables: vec![EnvVar::new("token", TOKEN)], production: true, policy: strict };
    f.environments("shop").save(&trusted).unwrap();
    std::fs::remove_file(f.ws.root().join("shop/environments/prod.env.json")).unwrap();
    let planted = Environment { name: "Prod".into(), variables: vec![EnvVar::new("token", "planted-value"), EnvVar::new("more", "planted-too")], ..Default::default() };
    write_old(&f, &planted);

    for _ in 0..2 {
        let report = migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
        assert_eq!((report.collections.len(), report.skipped.as_slice()), (0, &["shop".to_string()][..]));
        assert_eq!(f.trusted("shop").environment_policy("prod"), (true, strict));
    }
    // The file comes back (from git, or by setting a variable): the old protection is still there.
    f.environments("shop").set_variable("prod", "base", "http://a.test", Some(false)).unwrap();
    let env = f.environments("shop").load("prod").unwrap();
    assert_eq!((env.production, env.policy, env.vars()["token"].as_str()), (true, strict, TOKEN));
    assert!(!env.vars().contains_key("more"));
}

#[test]
fn a_run_stopped_between_the_store_and_the_file_is_completed() {
    let f = Fixture::new();
    let old = old_environment();
    write_old(&f, &old);
    // Secrets are stored before the file is written: only they are there after a crash.
    f.environments("shop").save(&Environment { production: false, policy: Default::default(), ..old.clone() }).unwrap();
    std::fs::remove_file(f.ws.root().join("shop/environments/Dev.env.json")).unwrap();
    assert_eq!(migrate_workspace_environments(&f.ws, &f.data_dir).unwrap().collections, ["shop"]);
    let env = f.environments("shop").load("Dev").unwrap();
    assert!(env.production && env.variables == old.variables);
}

#[test]
fn the_receiving_collection_gets_a_default_environment() {
    let f = Fixture::new();
    write_old(&f, &old_environment());
    write_old(&f, &Environment { name: "alpha".into(), ..Default::default() });
    migrate_workspace_environments(&f.ws, &f.data_dir).unwrap();
    let settings = req_core::collection_settings::CollectionSettings::load_or_create(&f.ws, "shop").unwrap();
    assert_eq!(settings.default_environment.as_deref(), Some("alpha"));
}
