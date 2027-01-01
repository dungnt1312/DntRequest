//! The list of profiles: names, limits, a file that somebody edited, planted or damaged, and two processes that write it.

mod profile_common;

use profile_common::AppData;
use req_core::profile_registry::{MAX_PROFILES, ProfileColor, ProfileKey};
use serde_json::{Value, json};

#[test]
fn a_profile_gets_an_id_of_its_own_and_a_folder() {
    let app = AppData::new();
    let work = app.create("  Work  ");
    assert_eq!((work.name.as_str(), work.folder.as_str(), work.mcp_port), ("Work", "work", Some(47822)));
    assert!(work.id.as_str().len() == 12 && work.id.as_str().chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    assert!(app.root(&work).is_dir());
    let listed = app.store.load();
    assert_eq!((listed.registry.profiles, listed.problem), (vec![work.clone()], None));
    // By id, by name in any case, and the default one.
    for asked in [work.id.as_str(), "work", "WORK"] {
        assert_eq!(app.store.find(asked), Some(ProfileKey::Other(work.id.clone())));
    }
    assert_eq!((app.store.find("default"), app.store.find("Personal")), (Some(ProfileKey::Default), None));
}

#[test]
fn a_name_is_text_and_never_a_path() {
    let app = AppData::new();
    for (name, folder) in [("..\\..\\evil", "evil"), ("CON", "profile-con"), ("\u{65e5}\u{672c}", "profile"), ("a/b:c*", "a-b-c"), ("A B", "a-b"), ("a  -  b", "a-b-2")] {
        assert_eq!(app.create(name).folder, folder, "{name}");
    }
    let below: Vec<_> = std::fs::read_dir(app.base.join("ReqStudio-profiles")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert!(below.len() == 6 && below.iter().all(|name| name.len() == 12 && name.chars().all(|c| c.is_ascii_alphanumeric())), "{below:?}");
    // What nobody sees is taken out: it could turn a title around.
    assert_eq!(app.create("Pay\u{202e}lla\u{200b}\n x").name, "Paylla x");
}

#[test]
fn names_are_unique_and_short_and_there_are_at_most_twenty() {
    let app = AppData::new();
    let work = app.create("Work");
    let refused = |name: &str| format!("{:#}", app.store.create(name, ProfileColor::Sky, &|_| true).unwrap_err());
    assert!(refused("wORK").contains("already"));
    assert!(refused("Default").contains("already") && refused("custom folder").contains("already"));
    assert!(refused(" \u{200b} ").contains("needs a name"));
    assert!(refused(&"x".repeat(41)).contains("40"));
    assert!(refused(work.id.as_str()).contains("already"), "--profile takes ids as well");
    app.create(&"x".repeat(40));
    for n in 2..MAX_PROFILES {
        app.create(&format!("p{n}"));
    }
    assert!(refused("one more").contains("20"));

    let other = app.store.find("p2").unwrap();
    assert!(app.store.edit(&other, "Work", ProfileColor::Sky).is_err());
    app.store.edit(&other, "P2", ProfileColor::Sky).unwrap();
    app.store.edit(&ProfileKey::Other(work.id.clone()), "Company", ProfileColor::Rose).unwrap();
    let company = app.store.load().registry.profile(&work.id).cloned().unwrap();
    assert_eq!((company.name.as_str(), company.color, company.folder.as_str()), ("Company", ProfileColor::Rose, "work"), "the folder keeps its name");
    // The default profile has a colour, but no other name.
    app.store.edit(&ProfileKey::Default, "Home", ProfileColor::Lime).unwrap();
    assert_eq!((app.store.load().registry.default.color, app.store.find("Home")), (ProfileColor::Lime, None));
}

#[test]
fn ports_of_closed_profiles_and_taken_ones_are_not_given_away() {
    let app = AppData::new();
    app.create("One");
    assert_eq!(app.store.create("Two", ProfileColor::Sky, &|port| port != 47823).unwrap().mcp_port, Some(47824));
    app.store.note_port(&app.store.find("One").unwrap(), 47825).unwrap();
    assert_eq!((app.create("Three").mcp_port, app.create("Four").mcp_port, app.create("Five").mcp_port), (Some(47822), Some(47823), Some(47826)));
}

#[test]
fn every_entry_of_the_file_is_checked() {
    let app = AppData::new();
    let victim = app.base.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let entry = |id: &str, name: &str, folder: &str| json!({"id": id, "name": name, "folder": folder, "data_root": victim});
    let good = entry("abcdefabcdef", "Good", "good");
    let bad = [
        entry("../../victim", "Path", "a1"), entry("ABCDEFABCDEF", "Upper", "a2"), entry("abc", "Short", "a3"), entry("abcdefabcdef", "Same id", "a4"),
        entry("bbbbbbbbbbbb", "GOOD", "a5"), entry("cccccccccccc", "a\u{202e}b", "a6"), entry("dddddddddddd", "", "a7"), entry("eeeeeeeeeeee", "Default", "a8"),
        entry("ffffffffffff", "Folder", "..\\x"), entry("gggggggggggg", "Folder 2", "good"), entry("hhhhhhhhhhhh", "Folder 3", "nul"), json!(5), json!({"name": "No id"}),
    ];
    let all: Vec<Value> = std::iter::once(good).chain(bad.iter().cloned()).collect();
    app.write_registry(&json!({"version": 1, "profiles": all}).to_string());
    let listed = app.store.load();
    assert_eq!((listed.registry.profiles.len(), listed.registry.ignored.len()), (1, bad.len()));
    assert_eq!(listed.registry.profiles[0].name, "Good");
    // The path in the file means nothing.
    let root = app.store.dirs().profile_root(&listed.registry.profiles[0].id);
    assert!(root.starts_with(app.base.join("ReqStudio-profiles")));
    // Somebody's work is not thrown away with the next change.
    app.create("New");
    let kept: Value = serde_json::from_slice(&std::fs::read(app.registry_file()).unwrap()).unwrap();
    assert_eq!(kept["profiles"].as_array().unwrap().len(), 2 + bad.len());
    assert_eq!(app.store.load().registry.profiles.len(), 2);
}

#[test]
fn a_damaged_file_offers_only_default_and_is_left_alone() {
    let app = AppData::new();
    std::fs::create_dir_all(app.base.join("ReqStudio-profiles").join("abcdefabcdef")).unwrap();
    let missing = app.store.load();
    assert!(missing.registry.profiles.is_empty() && missing.problem.unwrap().contains("missing"), "folders without a list are not guessed at");
    for damaged in ["", "{\"profiles\": [", "[]", "{\"profiles\": 5}", &" ".repeat(300 * 1024)] {
        app.write_registry(damaged);
        let listed = app.store.load();
        assert!(listed.registry.profiles.is_empty() && listed.problem.unwrap().contains("cannot be read"));
        assert!(app.store.create("New", ProfileColor::Sky, &|_| true).is_err());
        app.store.note_start(&ProfileKey::Default, 5, None).unwrap_err();
        assert_eq!(std::fs::read_to_string(app.registry_file()).unwrap(), damaged);
    }
}

#[test]
fn without_profiles_no_file_is_ever_written() {
    let app = AppData::new();
    app.store.note_start(&ProfileKey::Default, 5, Some(1)).unwrap();
    app.store.edit(&ProfileKey::Default, "Default", ProfileColor::Sky).unwrap();
    assert!(app.store.load().problem.is_none() && std::fs::read_dir(&app.base).unwrap().count() == 0);
}

/// Not a test of its own: what each child process of the next one does.
#[test]
#[ignore = "started by two_processes_write_the_list_at_once"]
fn child_that_creates_profiles() {
    let base = std::env::var_os("REQ_TEST_APPDATA").unwrap();
    let store = req_core::profile_store::ProfileStore::new(req_core::data_root::AppDirs::at(std::path::Path::new(&base)));
    let who = std::env::var("REQ_TEST_WHO").unwrap();
    for n in 0..8 {
        store.create(&format!("{who} {n}"), ProfileColor::Sky, &|_| true).unwrap();
        store.note_start(&ProfileKey::Default, n + 1, None).unwrap();
    }
}

#[test]
fn two_processes_write_the_list_at_once() {
    let app = AppData::new();
    let start = |who: &str| {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "child_that_creates_profiles", "--ignored"]).env("REQ_TEST_APPDATA", &app.base).env("REQ_TEST_WHO", who).spawn().unwrap()
    };
    let children = [start("a"), start("b")];
    assert!(children.into_iter().all(|mut child| child.wait().unwrap().success()));
    let registry = app.store.load().registry;
    let mut ports: Vec<_> = registry.profiles.iter().map(|p| p.mcp_port.unwrap()).collect();
    ports.sort();
    ports.dedup();
    assert_eq!((registry.profiles.len(), ports.len(), registry.ignored.len()), (16, 16, 0), "no change of either is lost");
    assert_eq!(std::fs::read_dir(app.base.join("ReqStudio")).unwrap().count(), 1, "no temporary file is left");
}