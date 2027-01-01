//! The settings tabs of a panel: which one opens, and what becomes of it when its folder moves.

use super::settings_part::SettingsPart;
use super::settings_tab_view::SettingsView;
use super::{SingleTab, Workbench};
use crate::test_profile::{window, workbench, workspace};
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;

fn path(text: &str) -> ItemPath {
    ItemPath::parse(text).unwrap()
}

fn shop(name: &str) -> Workspace {
    let ws = workspace(name);
    std::fs::create_dir_all(ws.root().join("shop/auth")).unwrap();
    std::fs::create_dir_all(ws.root().join("other")).unwrap();
    ws
}

fn show(workbench: &Entity<Workbench>, folder: &str, part: SettingsPart, cx: &mut VisualTestContext) {
    let tab = SingleTab::settings_of(&path(folder));
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.show_settings(&tab, Some(part), window, cx)));
}

/// Folder, whether the tab is the one of a collection, its part and whether hooks are unsaved.
fn tabs(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(String, bool, SettingsPart, bool)> {
    workbench.read_with(cx, |workbench, cx| {
        let tabs = workbench.settings_tabs.iter().filter_map(|tab| {
            let folder = tab.folder()?.as_str().to_string();
            let (is_collection, part) = match &tab.view {
                SettingsView::Collection(view) => (true, view.read(cx).part()),
                SettingsView::Folder(_, view) => (false, view.read(cx).part),
                _ => return None,
            };
            Some((folder, is_collection, part, tab.has_unsaved(cx)))
        });
        tabs.collect()
    })
}

fn type_hook(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let hooks = workbench.read_with(cx, |workbench, cx| match &workbench.settings_tabs[0].view {
        SettingsView::Collection(view) => view.read(cx).hooks.clone(),
        SettingsView::Folder(_, view) => view.read(cx).hooks.clone(),
        _ => panic!("no settings"),
    });
    cx.update(|window, cx| hooks.update(cx, |hooks, cx| hooks.type_before("req.setHeader('X-A', '1');", window, cx)));
    cx.run_until_parked();
}

fn moved(workbench: &Entity<Workbench>, ws: &Workspace, from: &str, to: &str, cx: &mut VisualTestContext) {
    std::fs::rename(ws.root().join(from), ws.root().join(to)).unwrap();
    cx.update(|window, cx| workbench.update(cx, |workbench, cx| workbench.retarget_tabs(&path(from), &path(to), true, window, cx)));
}

#[gpui_kit::test]
fn a_collection_has_one_settings_tab_whatever_is_asked_for(cx: &mut TestAppContext) {
    let ws = shop("one-tab");
    let cx = window(cx);
    let workbench = workbench(&ws, cx);
    for part in [SettingsPart::Environments, SettingsPart::Hooks, SettingsPart::Defaults, SettingsPart::Access] {
        show(&workbench, "shop", part, cx);
        assert_eq!(tabs(&workbench, cx), [("shop".to_string(), true, part, false)]);
    }
    show(&workbench, "shop", SettingsPart::Variables, cx);
    show(&workbench, "shop/auth", SettingsPart::Variables, cx);
    let expected = [("shop".to_string(), true, SettingsPart::Environments, false), ("shop/auth".to_string(), false, SettingsPart::Variables, false)];
    assert_eq!(tabs(&workbench, cx), expected);
}

#[gpui_kit::test]
fn the_settings_follow_their_folder_with_the_hooks_that_were_typed(cx: &mut TestAppContext) {
    let ws = shop("moved-tab");
    let cx = window(cx);
    let workbench = workbench(&ws, cx);
    show(&workbench, "shop", SettingsPart::Hooks, cx);
    type_hook(&workbench, cx);
    moved(&workbench, &ws, "shop", "store", cx);
    assert_eq!(tabs(&workbench, cx), [("store".to_string(), true, SettingsPart::Hooks, true)], "renamed");
    moved(&workbench, &ws, "store", "other/store", cx);
    assert_eq!(tabs(&workbench, cx), [("other/store".to_string(), false, SettingsPart::Hooks, true)], "a collection that became a folder");
    moved(&workbench, &ws, "other/store", "store", cx);
    assert_eq!(tabs(&workbench, cx), [("store".to_string(), true, SettingsPart::Hooks, true)], "and a collection again");
}
