//! Two profiles on the disk: what is a secret of one is nowhere in the other, and deleting one cannot reach anything else.

mod profile_common;

use profile_common::{AppData, files, holding};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::named_mutex::Presence;
use req_core::profile_registry::{Profile, ProfileKey};
use req_core::vault_readability::has_unreadable_secrets;
use req_core::workspace_store::Workspace;
use std::path::Path;

fn set_secret(data: &Path, workspace: &Path, secret: &str) {
    std::fs::create_dir_all(workspace.join("shop")).unwrap();
    let ws = Workspace::open(workspace).unwrap().with_data_dir(data);
    let dev = Environment { name: "dev".into(), variables: vec![EnvVar::new("token", secret)], ..Default::default() };
    CollectionEnvironments::open(&ws, "shop").unwrap().save(&dev).unwrap();
}

fn delete(app: &AppData, profile: &Profile, typed: &str) -> Result<(), String> {
    app.store.delete(&ProfileKey::Other(profile.id.clone()), typed).map(|left| assert_eq!(left, None)).map_err(|e| format!("{e:#}"))
}

#[test]
fn a_secret_is_in_its_own_root_only_and_goes_with_the_profile() {
    let app = AppData::new();
    let default = app.store.dirs().default_root();
    // One folder open in both: each has its own secrets for it.
    let shared = app.base.join("collections");
    set_secret(&default, &shared, "default-secret-4711");
    let before = files(&default);

    let work = app.create("Work");
    set_secret(&app.root(&work), &shared, "work-secret-0815");
    assert_eq!((holding(&app.root(&work), "work-secret-0815").len(), holding(&default, "work-secret-0815").len()), (1, 0));
    assert_eq!((holding(&default, "default-secret-4711").len(), holding(&app.root(&work), "default-secret-4711").len()), (1, 0));

    assert!(delete(&app, &work, "work").unwrap_err().contains("Type the name"));
    delete(&app, &work, "Work").unwrap();
    assert!(!app.root(&work).exists() && std::fs::read_dir(app.base.join("ReqStudio-profiles")).unwrap().count() == 0);
    assert_eq!(files(&default), before, "the default root is what it was before the profile, to the byte");
    assert!(shared.join("shop").is_dir(), "collections are not deleted");
}

/// As after copying the data folder to another computer, or for another Windows user: DPAPI refuses the vault.
#[test]
fn secrets_that_cannot_be_read_here_are_noticed_and_kept() {
    let app = AppData::new();
    let root = app.root(&app.create("Work"));
    assert!(!has_unreadable_secrets(&root), "no vault yet");
    set_secret(&root, &app.base.join("collections"), "work-secret-0815");
    assert!(!has_unreadable_secrets(&root));
    let vault = files(&root).into_keys().find(|path| path.extension().is_some_and(|e| e == "vault")).unwrap();
    let mut blob = std::fs::read(&vault).unwrap();
    let last = blob.len() - 1;
    blob[last] ^= 1;
    std::fs::write(&vault, &blob).unwrap();
    assert!(has_unreadable_secrets(&root));
    assert_eq!(std::fs::read(&vault).unwrap(), blob);
}

#[test]
fn an_open_profile_and_the_default_one_are_not_deleted() {
    let app = AppData::new();
    let work = app.create("Work");
    let key = ProfileKey::Other(work.id.clone());
    for name in [app.store.dirs().instance_name(&key), app.store.dirs().run_name(&key)] {
        let window = Presence::take(&name).unwrap().unwrap();
        assert!(delete(&app, &work, "Work").unwrap_err().contains("open"));
        drop(window);
    }
    assert!(app.store.delete(&ProfileKey::Default, "Default").is_err());
    // A file somebody still has open: nothing is deleted, not half of it.
    std::fs::write(app.root(&work).join("a.txt"), "a").unwrap();
    let held = std::fs::File::open(app.root(&work).join("a.txt")).unwrap();
    assert!(delete(&app, &work, "Work").unwrap_err().contains("in use"));
    assert!(app.root(&work).join("a.txt").exists() && app.store.find("Work").is_some());
    drop(held);
    delete(&app, &work, "Work").unwrap();
}

/// A junction needs no rights, unlike a symbolic link.
fn junction(link: &Path, to: &Path) {
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(to).stdout(std::process::Stdio::null()).status().unwrap();
    assert!(made.success());
}

#[test]
fn a_link_is_never_followed_out_of_the_profiles_folder() {
    let app = AppData::new();
    let victim = app.base.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("keep.txt"), "keep").unwrap();

    // The root itself is a junction: neither opened nor deleted.
    let work = app.create("Work");
    std::fs::remove_dir(app.root(&work)).unwrap();
    junction(&app.root(&work), &victim);
    assert!(delete(&app, &work, "Work").unwrap_err().contains("link"));
    assert!(app.store.checked_root(&ProfileKey::Other(work.id.clone())).unwrap_err().to_string().contains("link"));
    std::fs::remove_dir(app.root(&work)).unwrap();

    // One inside a root goes, what it leads to stays.
    std::fs::create_dir(app.root(&work)).unwrap();
    junction(&app.root(&work).join("inside"), &victim);
    delete(&app, &work, "Work").unwrap();
    assert!(!app.root(&work).exists() && victim.join("keep.txt").exists());

    // The folder of all profiles is one.
    let other = app.create("Other");
    let profiles = app.base.join("ReqStudio-profiles");
    std::fs::rename(&profiles, app.base.join("moved")).unwrap();
    junction(&profiles, &app.base.join("moved"));
    assert!(delete(&app, &other, "Other").unwrap_err().contains("link"));
    assert!(app.base.join("moved").join(other.id.as_str()).is_dir());
    std::fs::remove_dir(&profiles).unwrap();
}

#[test]
fn an_id_of_no_entry_deletes_nothing() {
    let app = AppData::new();
    let stray = app.base.join("ReqStudio-profiles").join("abcdefabcdef");
    std::fs::create_dir_all(&stray).unwrap();
    app.create("Work");
    let key = ProfileKey::Other(req_core::profile_registry::ProfileId::parse("abcdefabcdef").unwrap());
    assert!(app.store.delete(&key, "").is_err() && stray.is_dir());
}