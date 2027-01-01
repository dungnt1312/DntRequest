//! Which data a start works with: the arguments, the environment variable, the profile used last.

mod profile_common;

use profile_common::AppData;
use req_core::data_root::{DataRoot, RootKind, location_warning};
use req_core::profile_registry::ProfileKey;
use req_core::start_arguments::{StartArguments, StartChoice, choose_data_root};
use std::ffi::OsString;
use std::path::Path;

fn parse(args: &[&str]) -> StartArguments {
    StartArguments::parse(args.iter().map(OsString::from)).unwrap()
}

fn root(app: &AppData, args: &[&str], env: Option<&str>) -> DataRoot {
    match choose_data_root(&parse(args), env.map(OsString::from), &app.store).unwrap() {
        StartChoice::Root(root) => root,
        StartChoice::Ask { reason } => panic!("{reason}"),
    }
}

#[test]
fn arguments_come_before_the_variable_and_that_before_the_last_used() {
    let app = AppData::new();
    let default = app.base.join("ReqStudio");
    assert_eq!(root(&app, &[], None), DataRoot { dir: default.clone(), kind: RootKind::Default });
    let (work, home) = (app.create("Work"), app.create("Home"));
    app.store.note_start(&ProfileKey::Other(work.id.clone()), 20, None).unwrap();
    app.store.note_start(&ProfileKey::Other(home.id.clone()), 10, None).unwrap();

    assert_eq!(root(&app, &[], None).dir, app.root(&work), "the last used");
    assert_eq!(root(&app, &["run", "shop"], None).dir, default, "scripts keep what they had");
    assert_eq!(root(&app, &["run", "shop", "--profile", "home"], None).dir, app.root(&home));
    assert_eq!(root(&app, &[], Some(r"C:\temp\x")), DataRoot { dir: r"C:\temp\x".into(), kind: RootKind::Custom });
    assert_eq!(root(&app, &["--profile", home.id.as_str()], Some(r"C:\temp\x")).dir, app.root(&home));
    assert_eq!(root(&app, &["--data-dir", r"C:\temp\y"], Some(r"C:\temp\x")).dir, Path::new(r"C:\temp\y"));
    assert_eq!(root(&app, &["--profile", "default"], None).dir, default);
    assert_eq!(root(&app, &["--profile", "Work"], None).workspace_folder(Path::new(r"C:\Docs")), Path::new(r"C:\Docs\ReqStudio-profiles\work"));
    assert_eq!(root(&app, &["--profile", "default"], None).workspace_folder(Path::new(r"C:\Docs")), Path::new(r"C:\Docs\ReqStudio"));

    app.store.note_start(&ProfileKey::Default, 30, None).unwrap();
    assert_eq!(root(&app, &[], None).dir, default);
}

#[test]
fn an_unknown_profile_asks_and_creates_nothing() {
    let app = AppData::new();
    for args in [&["--profile", "Work"][..], &["--profile", "..\\x"], &["--profile", "a\u{202e}b"], &["--profile", ""]] {
        let StartChoice::Ask { reason } = choose_data_root(&parse(args), None, &app.store).unwrap() else { panic!("{args:?}") };
        assert!(reason.contains("no profile") && !reason.contains('\u{202e}'), "{reason}");
    }
    assert_eq!(std::fs::read_dir(&app.base).unwrap().count(), 0);
}

#[test]
fn bad_arguments_are_errors() {
    let app = AppData::new();
    for args in [&["--profile"][..], &["run", "x", "--profile"], &["--data-dir"], &["--profile", "a", "--profile", "b"]] {
        assert!(StartArguments::parse(args.iter().map(OsString::from)).is_err(), "{args:?}");
    }
    let error = |args: &[&str], env: Option<&str>| choose_data_root(&parse(args), env.map(OsString::from), &app.store).err().unwrap().to_string();
    assert!(error(&["--profile", "default", "--data-dir", r"C:\x"], None).contains("not both"));
    assert!(error(&["--data-dir", r"\\server\share"], None).starts_with("--data-dir must be a full path"));
    assert!(error(&[], Some("relative")).starts_with("REQ_STUDIO_DATA_DIR must be"));
    let run = parse(&["run", "shop/a", "--profile", "x", "--env", "dev"]);
    assert_eq!(run.run.unwrap(), ["shop/a", "--env", "dev"]);
    assert!(parse(&["shop", "run"]).run.is_none());
}

#[test]
fn a_synced_folder_is_warned_about() {
    let synced = [Path::new(r"C:\Users\a\OneDrive - Firm").to_path_buf()];
    assert!(location_warning(Path::new(r"c:\users\A\onedrive - firm\data"), &synced).unwrap().contains("synced"));
    assert!(location_warning(Path::new(r"C:\Users\a\Dropbox\x"), &[]).is_some());
    assert!(location_warning(Path::new(r"C:\Users\a\Google Drive\x"), &[]).is_some());
    assert_eq!(location_warning(Path::new(r"C:\Users\a\AppData\ReqStudio"), &synced), None);
}