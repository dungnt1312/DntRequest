//! The encrypted vault and the environment files that lean on it.

mod common;

use common::{Fixture, contains};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::trusted_collection_store::TrustedCollection;
use req_core::workspace_store::Workspace;

const SECRET: &str = "s3cr3t-value-123";

fn plain(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

fn dev() -> Environment {
    Environment { name: "dev".into(), variables: vec![plain("base", "http://a.test"), EnvVar::new("token", SECRET)], ..Default::default() }
}

fn setup() -> (Fixture, CollectionEnvironments, String) {
    let f = Fixture::new();
    let store = CollectionEnvironments::open(&f.ws, "shop").unwrap();
    let id = TrustedCollection::open(&f.ws, "shop").unwrap().id().to_string();
    (f, store, id)
}

#[test]
fn round_trip_and_no_plain_secret_on_disk() {
    let (f, store, id) = setup();
    store.save(&dev()).unwrap();
    assert_eq!(store.load("dev").unwrap(), dev());
    let vault = std::fs::read(f.data_dir.join("vault").join(format!("{id}.vault"))).unwrap();
    let file = std::fs::read(f.ws.root().join("shop/environments/dev.env.json")).unwrap();
    assert!(!contains(&vault, SECRET) && !contains(&file, SECRET));
    assert!(contains(&file, "http://a.test"));
    assert_eq!(store.load("DEV").unwrap().vars()["token"], SECRET);
}

#[test]
fn missing_vault_is_empty_and_damaged_one_is_an_error() {
    let (f, store, id) = setup();
    store.save(&dev()).unwrap();
    let file = f.data_dir.join("vault").join(format!("{id}.vault"));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(store.load("dev").unwrap().vars()["token"], "");
    std::fs::write(&file, b"garbage").unwrap();
    assert!(store.load("dev").is_err());
    assert!(TrustedCollection::open(&f.ws, "shop").is_err());
}

#[test]
fn rename_delete_and_unsecreting_move_the_values() {
    let (f, store, id) = setup();
    let vault = f.data_dir.join("vault").join(format!("{id}.vault"));
    store.save(&dev()).unwrap();
    store.rename("dev", "staging").unwrap();
    assert_eq!(store.load("staging").unwrap().vars()["token"], SECRET);
    store.rename("staging", "Staging").unwrap();
    assert_eq!(store.load("Staging").unwrap().vars()["token"], SECRET);

    let mut open = store.load("Staging").unwrap();
    open.variables[1].secret = false;
    store.save(&open).unwrap();
    assert_eq!(store.load("Staging").unwrap(), open);

    store.save(&dev()).unwrap();
    assert!(store.rename("dev", "Staging").is_err());
    store.delete("dev").unwrap();
    store.delete("dev").unwrap();
    // A later environment of the same name starts without the old values.
    store.set_variable("dev", "other", "1234", None).unwrap();
    assert!(!store.load("dev").unwrap().vars().contains_key("token"));
    assert!(vault.is_file());
}

#[test]
fn conflicting_duplicate_secret_is_refused() {
    let (_f, store, _id) = setup();
    let mut env = dev();
    env.variables.push(EnvVar::new("token", "another-value"));
    let error = store.save(&env).unwrap_err().to_string();
    assert!(error.contains("token") && !error.contains("another-value"), "{error}");
}

const WRITER: &str = "REQ_TEST_VAULT_WRITER";
const WRITES: usize = 25;

/// Not a test of its own: one of the processes of the next one.
#[test]
#[ignore = "started by two_processes_lose_no_write"]
fn vault_writer() {
    let Ok(job) = std::env::var(WRITER) else { return };
    let (name, dir) = job.split_once('|').unwrap();
    let ws = Workspace::open(std::path::Path::new(dir).join("workspace")).unwrap().with_data_dir(std::path::Path::new(dir).join("data"));
    let store = CollectionEnvironments::open(&ws, "shop").unwrap();
    for n in 0..WRITES {
        store.set_variable("dev", &format!("{name}-{n}"), &format!("value-of-{name}-{n}"), Some(true)).unwrap();
        TrustedCollection::open(&ws, "shop").unwrap().set_environment_policy(&format!("{name}-{n}"), true, Default::default()).unwrap();
    }
}

/// The app and `ReqStudio.exe run` are two processes with one vault.
#[test]
fn two_processes_lose_no_write() {
    let (f, store, _) = setup();
    store.save(&dev()).unwrap();
    let start = |name: &str| std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "vault_writer", "--ignored"]).env(WRITER, format!("{name}|{}", f.dir.display())).stdout(std::process::Stdio::null()).spawn().unwrap();
    let mut writers = [start("app"), start("cli")];
    for writer in &mut writers {
        assert!(writer.wait().unwrap().success());
    }
    let (kept, trusted) = (store.load("dev").unwrap().vars(), TrustedCollection::open(&f.ws, "shop").unwrap());
    assert_eq!(kept.len(), 2 + 2 * WRITES);
    for name in ["app", "cli"] {
        for n in 0..WRITES {
            assert_eq!(kept[&format!("{name}-{n}")], format!("value-of-{name}-{n}"));
            assert!(trusted.environment_policy(&format!("{name}-{n}")).0, "{name}-{n}");
        }
    }
}
