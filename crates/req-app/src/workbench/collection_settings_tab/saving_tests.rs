//! What the settings of a collection say about edits that are not in the file, and what becomes of those.

use super::super::settings_saved::SaveState;
use super::CollectionSettingsView;
use super::cookies::CookieList;
use super::view_tests::{TOKEN, rows, settings, shop, value_of};
use gpui_kit::{Entity, VisualTestContext};
use req_core::caller_policy::{Access, Caller};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::workspace_store::Workspace;
use std::path::PathBuf;

pub(super) type View = Entity<CollectionSettingsView>;

pub(super) fn state(view: &View, cx: &mut VisualTestContext) -> SaveState {
    view.read_with(cx, |view, cx| view.save_state(cx))
}

/// Types `text` in place of the value of `name` and lets the pause after typing pass.
pub(super) fn retype(view: &View, name: &str, text: &str, cx: &mut VisualTestContext) {
    let value = value_of(view, name, cx);
    cx.update(|window, cx| value.update(cx, |value, cx| value.replace_all(text.to_string(), window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| view.update(cx, |view, cx| view.save_and_refresh(window, cx)));
}

pub(super) fn rename(view: &View, from: &str, to: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_name_box(Some(from.into()), window, cx);
            view.prompt.as_ref().unwrap().input.clone().update(cx, |input, cx| input.replace_all(to.to_string(), window, cx));
            view.submit_name_box(window, cx);
        })
    });
}

fn deny_agents(view: &View, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| view.choose_access("Dev", Caller::Mcp, Some(Access::Deny), cx));
}

fn file_of_dev(ws: &Workspace) -> PathBuf {
    let folder = ws.root().join("shop/environments");
    std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).find(|path| path.file_name().unwrap().to_string_lossy().to_lowercase().starts_with("dev.")).unwrap()
}

#[gpui_kit::test]
fn a_rename_keeps_what_is_not_saved_yet_and_does_not_call_it_saved(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("rename-short-secret");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", "abc", cx);
    rename(&view, "Dev", "Test", cx);
    let store = CollectionEnvironments::open(&ws, "shop").unwrap();
    assert_eq!(store.load("Test").unwrap().variables[1].value, TOKEN, "renamed");
    assert_eq!(value_of(&view, "token", cx).read_with(cx, |value, _| value.value().to_string()), "abc", "still in its row");
    assert_eq!(state(&view, cx), SaveState::Waiting);
    cx.update(|window, cx| view.update(cx, |view, cx| view.reload_if_changed(window, cx)));
    assert_eq!(state(&view, cx), SaveState::Waiting, "the workbench tells the tab that something changed");
    // The rest of the typing goes to the new name.
    retype(&view, "token", "abc-and-long-enough", cx);
    assert_eq!(state(&view, cx), SaveState::Saved);
    assert_eq!(store.load("Test").unwrap().variables[1].value, "abc-and-long-enough");
    assert!(store.find("Dev").unwrap().is_none(), "the old name does not come back");
}

#[gpui_kit::test]
fn another_setting_that_was_saved_does_not_hide_a_variable_that_was_not(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("failed-variable");
    let (view, cx) = settings(&ws, cx);
    let file = file_of_dev(&ws);
    let before = std::fs::read(&file).unwrap();
    std::fs::write(&file, "{ broken").unwrap();
    retype(&view, "host", "http://127.0.0.1", cx);
    assert!(matches!(state(&view, cx), SaveState::Failed(_)));
    deny_agents(&view, cx);
    assert_eq!(view.read_with(cx, |view, _| view.policies["Dev"].1.mcp), Some(Access::Deny), "that one is saved");
    assert!(matches!(state(&view, cx), SaveState::Failed(_)));
    std::fs::write(&file, before).unwrap();
    view.update(cx, |view, cx| view.save_now(cx));
    assert_eq!(state(&view, cx), SaveState::Saved);
}

#[gpui_kit::test]
fn a_value_without_a_name_is_not_called_saved(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("no-name");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "", TOKEN, cx);
    assert_eq!(state(&view, cx), SaveState::Waiting);
    deny_agents(&view, cx);
    assert_eq!(state(&view, cx), SaveState::Waiting);
    // Another row is saved meanwhile.
    retype(&view, "host", "http://127.0.0.1", cx);
    assert_eq!(CollectionEnvironments::open(&ws, "shop").unwrap().load("Dev").unwrap().variables[0].value, "http://127.0.0.1");
    assert_eq!(state(&view, cx), SaveState::Waiting);
}

#[gpui_kit::test]
fn all_environments_do_not_hide_what_waits_in_one(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("all-after-short-secret");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", "abc", cx);
    view.update(cx, |view, cx| view.choose_all(cx));
    assert_eq!(state(&view, cx), SaveState::Waiting);
    deny_agents(&view, cx);
    assert_eq!(state(&view, cx), SaveState::Waiting, "not \"Saved\"");
}

#[gpui_kit::test]
fn a_refused_name_is_no_unsaved_setting(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("refused-name");
    let (view, cx) = settings(&ws, cx);
    rename(&view, "Dev", "Live", cx);
    view.read_with(cx, |view, _| assert!(view.prompt.is_some() && view.names.contains(&"Dev".to_string()), "refused, and the box stays"));
    assert_eq!(state(&view, cx), SaveState::Untouched);
}

#[gpui_kit::test]
fn a_shown_cookie_is_hidden_when_the_environment_changes(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("shown-cookie");
    let (view, cx) = settings(&ws, cx);
    // Both lists are the same: the names and domains tell nothing about whose value it is.
    let show = |view: &mut CollectionSettingsView| view.cookies.revealed = Some((0, TOKEN.into()));
    let shown = |list: &CookieList| list.revealed.is_some();
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            show(view);
            view.reload_cookies();
            assert!(shown(&view.cookies), "nothing changed");
            view.edit("Live", window, cx);
            assert!(!shown(&view.cookies));
            show(view);
            view.choose_all(cx);
            assert!(!shown(&view.cookies));
        })
    });
}

#[gpui_kit::test]
fn escape_closes_the_box_for_a_name(cx: &mut gpui_kit::TestAppContext) {
    let ws = shop("escape-name");
    let (view, cx) = settings(&ws, cx);
    let shown = view.clone();
    let (_, cx) = cx.add_window_view(|_, _| super::view_tests::Shown(shown));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.fit(1000., cx);
            view.open_name_box(Some("Dev".into()), window, cx);
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |view, _| assert!(view.prompt.is_none() && view.names.contains(&"Dev".to_string())));
    assert_eq!(rows(&view, cx).len(), 3, "nothing else happened");
}
