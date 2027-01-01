//! What was typed in a variable and cannot be saved yet, when other rows take its place in the tab.

use super::super::modals::{Discard, Modal};
use super::super::settings_part::SettingsPart;
use super::super::settings_saved::SaveState;
use super::super::settings_tab_view::SettingsView;
use super::super::SingleTab;
use super::saving_tests::{View, rename, retype, state};
use super::view_tests::{TOKEN, rows, settings, shop, value_of};
use crate::test_profile::{window, workbench};
use gpui_kit::{TestAppContext, VisualTestContext};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;

/// Too short to be a secret.
pub(super) const SHORT: &str = "abc";
pub(super) const OTHER: &str = "made-up-value-2";

pub(super) fn edit(view: &View, name: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| view.update(cx, |view, cx| view.edit(name, window, cx)));
}

/// (name, value) of every row.
pub(super) fn shown(view: &View, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    view.read_with(cx, |view, cx| view.editor.as_ref().unwrap().rows.iter().map(|row| (row.key.read(cx).value().to_string(), row.value.read(cx).value().to_string())).collect())
}

pub(super) fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

/// (name, value) as another program reads them.
pub(super) fn stored(ws: &Workspace, environment: &str) -> Vec<(String, String)> {
    CollectionEnvironments::open(ws, "shop").unwrap().load(environment).unwrap().variables.into_iter().map(|var| (var.key, var.value)).collect()
}

/// What another program does to an environment.
pub(super) fn outside(ws: &Workspace, environment: &str, change: impl FnOnce(&mut Vec<EnvVar>)) {
    let store = CollectionEnvironments::open(ws, "shop").unwrap();
    let mut environment = store.load(environment).unwrap();
    change(&mut environment.variables);
    store.save(&environment).unwrap();
}

pub(super) fn reload(view: &View, cx: &mut VisualTestContext) {
    cx.update(|window, cx| view.update(cx, |view, cx| view.reload_if_changed(window, cx)));
}

pub(super) const HOST: (&str, &str) = ("host", "http://localhost");
pub(super) const EMPTY: (&str, &str) = ("", "");

#[gpui_kit::test]
fn a_short_secret_is_there_again_after_another_environment(cx: &mut TestAppContext) {
    let ws = shop("kept-short-secret");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    // It was shown when the user left.
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            let row = view.editor.as_mut().unwrap().rows.iter_mut().find(|row| *row.key.read(cx).value() == *"token").unwrap();
            row.revealed = true;
            row.value.clone().update(cx, |value, cx| value.set_masked(false, window, cx));
        })
    });
    edit(&view, "Live", cx);
    assert_eq!(shown(&view, cx), pairs(&[EMPTY]), "not under another environment");
    assert_eq!(state(&view, cx), SaveState::Waiting, "the tab still holds something that is not saved");
    view.read_with(cx, |view, _| assert!(view.is_unsaved("Dev") && !view.is_unsaved("Live"), "the list says where"));
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), pairs(&[HOST, ("token", SHORT), EMPTY]));
    assert_eq!(state(&view, cx), SaveState::Waiting);
    view.read_with(cx, |view, cx| {
        let row = &view.editor.as_ref().unwrap().rows[1];
        assert!(row.secret && !row.revealed && row.value.read(cx).presentation().is_masked(), "hidden again");
    });
    assert_eq!(stored(&ws, "Dev"), pairs(&[HOST, ("token", TOKEN)]));
    retype(&view, "token", OTHER, cx);
    assert_eq!(state(&view, cx), SaveState::Saved);
    assert_eq!((stored(&ws, "Dev"), stored(&ws, "Live")), (pairs(&[HOST, ("token", OTHER)]), vec![]));
}

#[gpui_kit::test]
fn a_value_without_a_name_is_there_again_after_all_environments(cx: &mut TestAppContext) {
    let ws = shop("kept-no-name");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "", OTHER, cx);
    view.update(cx, |view, cx| view.choose_all(cx));
    assert_eq!(state(&view, cx), SaveState::Waiting);
    reload(&view, cx);
    let files = std::fs::read_dir(ws.root().join("shop/environments")).unwrap().map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap());
    assert!(files.into_iter().all(|text| !text.contains(OTHER)), "in memory only");
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), pairs(&[HOST, ("token", TOKEN), ("", OTHER), EMPTY]));
    assert_eq!(state(&view, cx), SaveState::Waiting);
}

#[gpui_kit::test]
fn what_is_typed_beside_a_short_secret_is_kept_too(cx: &mut TestAppContext) {
    let ws = shop("kept-beside");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    retype(&view, "host", "http://127.0.0.1", cx);
    edit(&view, "Live", cx);
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), pairs(&[("host", "http://127.0.0.1"), ("token", SHORT), EMPTY]));
    retype(&view, "token", OTHER, cx);
    assert_eq!(stored(&ws, "Dev"), pairs(&[("host", "http://127.0.0.1"), ("token", OTHER)]));
}

#[gpui_kit::test]
fn the_same_name_in_two_environments_is_two_values(cx: &mut TestAppContext) {
    let ws = shop("kept-same-name");
    outside(&ws, "Live", |variables| variables.push(EnvVar::new("token", TOKEN)));
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    edit(&view, "Live", cx);
    assert_eq!(shown(&view, cx), pairs(&[("token", TOKEN), EMPTY]));
    retype(&view, "token", "xyz", cx);
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), pairs(&[HOST, ("token", SHORT), EMPTY]));
    edit(&view, "Live", cx);
    assert_eq!(shown(&view, cx), pairs(&[("token", "xyz"), EMPTY]));
    retype(&view, "token", OTHER, cx);
    assert_eq!(state(&view, cx), SaveState::Waiting, "that of Dev is still not saved");
    assert_eq!((stored(&ws, "Dev"), stored(&ws, "Live")), (pairs(&[HOST, ("token", TOKEN)]), pairs(&[("token", OTHER)])));
}

#[gpui_kit::test]
fn a_copy_of_the_environment_does_not_get_it(cx: &mut TestAppContext) {
    let ws = shop("kept-duplicate");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    cx.update(|window, cx| view.update(cx, |view, cx| view.duplicate("Dev", window, cx)));
    assert_eq!(shown(&view, cx), pairs(&[HOST, ("token", TOKEN), EMPTY]));
    assert_eq!(view.read_with(cx, |view, _| view.editor.as_ref().unwrap().name.clone()), "Dev copy");
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), pairs(&[HOST, ("token", SHORT), EMPTY]));
}

#[gpui_kit::test]
fn a_deleted_environment_takes_it_along_and_a_renamed_one_keeps_it(cx: &mut TestAppContext) {
    let ws = shop("kept-delete-rename");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    edit(&view, "Live", cx);
    rename(&view, "Live", "Test", cx);
    retype(&view, "", OTHER, cx);
    rename(&view, "Test", "Stage", cx);
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx)[1].1, SHORT, "the rename of another one is nothing to it");
    edit(&view, "Stage", cx);
    assert_eq!(shown(&view, cx), pairs(&[("", OTHER), EMPTY]));
    cx.update(|window, cx| view.update(cx, |view, cx| view.delete_environment("Dev", window, cx)));
    let dev = Environment { name: "Dev".into(), variables: vec![EnvVar::new("token", TOKEN)], ..Default::default() };
    CollectionEnvironments::open(&ws, "shop").unwrap().save(&dev).unwrap();
    reload(&view, cx);
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), pairs(&[("token", TOKEN), EMPTY]), "a new one of that name");
    assert_eq!(rows(&view, cx).len(), 2);
    assert_eq!(value_of(&view, "token", cx).read_with(cx, |value, _| value.value().to_string()), TOKEN);
}

#[gpui_kit::test]
fn closing_the_tab_or_the_window_asks_first(cx: &mut TestAppContext) {
    let ws = shop("kept-closing");
    let cx = window(cx);
    let workbench = workbench(&ws, cx);
    let tab = SingleTab::settings_of(&ItemPath::parse("shop").unwrap());
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.show_settings(&tab, Some(SettingsPart::Environments), window, cx)));
    let (id, view) = workbench.read_with(cx, |workbench, _| match &workbench.settings_tabs[0].view {
        SettingsView::Collection(view) => (workbench.settings_tabs[0].id, view.clone()),
        _ => panic!("no collection"),
    });
    edit(&view, "Dev", cx);
    retype(&view, "token", SHORT, cx);
    for shown in ["Dev", "Live"] {
        edit(&view, shown, cx);
        workbench.update(cx, |workbench, cx| {
            workbench.request_close_tab(id, cx);
            assert!(matches!(workbench.modal.take(), Some(Modal::ConfirmDiscard(Discard::Tab(asked))) if asked == id), "{shown}");
            assert!(workbench.may_close_all(cx).is_err() && workbench.prepare_to_leave(cx).is_err());
            assert!(!workbench.confirm_quit(cx), "asks");
            assert!(workbench.confirm_quit(cx), "closed again");
            workbench.modal = None;
        });
    }
    edit(&view, "Dev", cx);
    // Saved without a question, although the pause after typing has not passed.
    let value = value_of(&view, "token", cx);
    cx.update(|window, cx| value.update(cx, |value, cx| value.replace_all(OTHER, window, cx)));
    workbench.update(cx, |workbench, cx| workbench.request_close_tab(id, cx));
    workbench.read_with(cx, |workbench, _| assert!(workbench.modal.is_none() && workbench.settings_tabs.is_empty()));
    assert_eq!(stored(&ws, "Dev")[1].1, OTHER);
}
