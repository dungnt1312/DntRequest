//! Colours of folders set and read by agents: over MCP, in chat, staged in review mode, and taken back.

mod bulk_common;
mod common;
mod mcp_common;

use bulk_common::{chat, files, lines, over_mcp};
use common::{Fixture, path, run, run_error};
use req_core::caller_policy::{Access, Caller};
use req_core::chat_write_session::SharedJournal;
use req_core::folder_colors::{FOLDER_COLOR_NAMES, FolderColors, set_folder_color};
use serde_json::{Value, json};

fn color(f: &Fixture, folder: &str) -> Option<String> {
    FolderColors::load(&f.ws).of(&path(folder)).map(String::from)
}

fn paint(folder: &str, color: Value) -> Value {
    json!({"path": folder, "settings": {"color": color}})
}

fn shop() -> Fixture {
    let f = Fixture::new();
    run(&f.context(Caller::Chat), "create_folder", json!({"path": "shop/users"}));
    f
}

#[test]
fn a_colour_is_set_read_and_cleared_and_is_no_file_of_the_workspace() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    let before = files(&f);
    let saved = run(&ctx, "save_folder_settings", paint("shop/users", json!("rEd")));
    assert_eq!(saved["settings"]["color"], "Red", "as the app writes it");
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Red"));
    run(&ctx, "save_folder_settings", paint("shop", json!("Blue")));
    assert_eq!(files(&f), before, "neither folder.json nor collection.json");

    assert_eq!(run(&ctx, "read_folder_settings", json!({"path": "shop/users"}))["settings"]["color"], "Red");
    let listed = run(&ctx, "list_items", json!({}));
    assert_eq!((&listed["items"][0]["color"], &listed["items"][0]["children"][0]["color"]), (&json!("Blue"), &json!("Red")));

    run(&ctx, "save_folder_settings", paint("shop/users", Value::Null));
    assert_eq!(color(&f, "shop/users"), None);
    assert!(run(&ctx, "list_items", json!({"path": "shop"}))["items"][0].get("color").is_none());
}

#[test]
fn a_colour_goes_along_with_other_settings() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    run(&ctx, "save_folder_settings", json!({"path": "shop/users", "settings": {"color": "Pink", "base_url": "http://a.test"}}));
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Pink"));
    let file = f.file("shop/users/folder.json");
    assert!(file.contains("a.test") && !file.contains("color") && !file.contains("Pink"), "{file}");
    // What was read can be sent back.
    let read = run(&ctx, "read_folder_settings", json!({"path": "shop/users"}));
    run(&ctx, "save_folder_settings", json!({"path": "shop/users", "settings": {"color": read["settings"]["color"], "base_url": read["settings"]["base_url"]}}));
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Pink"));
}

#[test]
fn an_unknown_colour_names_the_known_ones_and_changes_nothing() {
    let f = shop();
    let ctx = f.context(Caller::Mcp);
    for wrong in [json!("Orange"), json!("#f0607a"), json!(7), json!("")] {
        let error = run_error(&ctx, "save_folder_settings", json!({"path": "shop/users", "settings": {"color": wrong, "docs": "x"}}));
        assert!(FOLDER_COLOR_NAMES.iter().all(|name| error.contains(name)), "{error}");
    }
    assert!(color(&f, "shop/users").is_none() && !f.ws.root().join("shop/users/folder.json").exists());
    assert!(run_error(&ctx, "save_folder_settings", paint("shop/nowhere", json!("Red"))).contains("shop/nowhere"));
}

#[test]
fn the_question_shows_the_colour_and_undo_brings_the_old_one_back() {
    let f = shop();
    set_folder_color(&f.ws, &path("shop/users"), Some("Green")).unwrap();
    let told = over_mcp(&f, Access::Ask, || true, "save_folder_settings", &paint("shop/users", json!("Blue")));
    assert!(!told.failed, "{}", told.text);
    assert_eq!(lines(&told.asked[0]), "Color: shop/users: Green → Blue\n");
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Blue"));

    let journal = SharedJournal::default();
    chat(&f, false, &journal).run("1", "save_folder_settings", &paint("shop/users", Value::Null)).unwrap();
    assert_eq!(color(&f, "shop/users"), None);
    let report = journal.lock().unwrap().undo_turn(1, &f.ws);
    assert!(report.skipped.is_empty(), "{report:?}");
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Blue"));
}

#[test]
fn a_colour_the_user_changed_since_is_not_taken_back() {
    let f = shop();
    let journal = SharedJournal::default();
    chat(&f, false, &journal).run("1", "save_folder_settings", &paint("shop/users", json!("Red"))).unwrap();
    set_folder_color(&f.ws, &path("shop/users"), Some("Yellow")).unwrap();
    assert_eq!(journal.lock().unwrap().undo_turn(1, &f.ws).skipped.len(), 1);
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Yellow"));
}

#[test]
fn a_yes_to_one_colour_is_none_after_the_user_chose_another() {
    let f = shop();
    let ws = f.ws.clone();
    let answer = move || set_folder_color(&ws, &path("shop/users"), Some("Yellow")).is_ok();
    let told = over_mcp(&f, Access::Ask, answer, "save_folder_settings", &paint("shop/users", json!("Blue")));
    assert!(told.failed, "{}", told.text);
    assert_eq!(color(&f, "shop/users").as_deref(), Some("Yellow"));
}

#[test]
fn a_staged_colour_is_seen_by_the_chat_applied_and_discarded() {
    let f = shop();
    set_folder_color(&f.ws, &path("shop"), Some("Purple")).unwrap();
    let journal = SharedJournal::default();
    let session = chat(&f, true, &journal);
    session.run("1", "save_folder_settings", &paint("shop/users", json!("Red"))).unwrap();
    assert_eq!(color(&f, "shop/users"), None, "only proposed");
    let seen = session.run("2", "list_items", &json!({})).unwrap();
    assert_eq!((&seen["items"][0]["color"], &seen["items"][0]["children"][0]["color"]), (&json!("Purple"), &json!("Red")), "the colours of the user are known to the copy");
    assert_eq!(session.run("3", "read_folder_settings", &json!({"path": "shop/users"})).unwrap()["settings"]["color"], "Red");

    session.run("4", "save_folder_settings", &paint("shop", json!("Pink"))).unwrap();
    let (first, second) = { let journal = journal.lock().unwrap(); (journal.find(1, "1").unwrap().id, journal.find(1, "4").unwrap().id) };
    journal.lock().unwrap().discard(second).unwrap();
    journal.lock().unwrap().apply(first, &f.ws).unwrap();
    assert_eq!((color(&f, "shop").as_deref(), color(&f, "shop/users").as_deref()), (Some("Purple"), Some("Red")));
    assert!(!f.ws.root().join("shop/users/folder.json").exists());
}

#[test]
fn many_folders_are_made_with_their_colours_in_one_call() {
    let f = shop();
    let args = json!({"requests": [{"path": "api/a/one", "request": {"url": "http://a.test"}}], "folders": ["api/plain", {"path": "api/a", "color": "green"}, {"path": "shop/users", "color": "Red"}, {"path": "api/later"}]});
    let told = over_mcp(&f, Access::Ask, || true, "save_requests", &args);
    assert!(!told.failed, "{}", told.text);
    let question = lines(&told.asked[0]);
    assert!(question.contains("Colors: api/a: default → Green, shop/users: default → Red"), "{question}");
    assert_eq!((color(&f, "api/a").as_deref(), color(&f, "shop/users").as_deref(), color(&f, "api/plain")), (Some("Green"), Some("Red"), None));
    assert!(f.ws.root().join("api/later").is_dir());

    let ctx = f.context(Caller::Mcp);
    let error = run_error(&ctx, "save_requests", json!({"requests": [], "folders": [{"path": "new"}, {"path": "api/x", "color": "Teal"}]}));
    assert!(error.contains("folders[1]") && error.contains("Purple") && !f.ws.root().join("new").exists(), "{error}");
    assert!(run_error(&ctx, "save_requests", json!({"requests": [], "folders": [{"path": "new", "colour": "Red"}]})).contains("colour"));
    let only_color = run(&ctx, "save_requests", json!({"requests": [], "folders": [{"path": "api/plain", "color": "Blue"}]}));
    assert_eq!(only_color["folders"], json!(["api/plain"]));
}
