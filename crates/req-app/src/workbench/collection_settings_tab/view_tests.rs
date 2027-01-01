//! The settings of a collection as a user works with them, on real files of a scratch profile.

use super::super::folder_settings_tab::FolderSettingsView;
use super::super::settings_part::SettingsPart;
use super::super::settings_saved::SaveState;
use super::variable_type::VariableType;
use super::CollectionSettingsView;
use crate::test_profile::{window, workspace};
use gpui_kit::component::input::InputState;
use gpui_kit::{AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;

/// Made up. Long enough to be a secret.
pub(super) const TOKEN: &str = "made-up-value-1";

pub(super) fn shop(name: &str) -> Workspace {
    let ws = workspace(name);
    std::fs::create_dir_all(ws.root().join("shop")).unwrap();
    let store = CollectionEnvironments::open(&ws, "shop").unwrap();
    let text = EnvVar { secret: false, ..EnvVar::new("host", "http://localhost") };
    store.save(&Environment { name: "Dev".into(), variables: vec![text, EnvVar::new("token", TOKEN)], ..Default::default() }).unwrap();
    store.save(&Environment { name: "Live".into(), ..Default::default() }).unwrap();
    ws
}

fn saved(ws: &Workspace) -> Vec<EnvVar> {
    CollectionEnvironments::open(ws, "shop").unwrap().load("Dev").unwrap().variables
}

pub(super) fn settings<'a>(ws: &Workspace, cx: &'a mut TestAppContext) -> (Entity<CollectionSettingsView>, &'a mut VisualTestContext) {
    let cx = window(cx);
    let ws = ws.clone();
    let view = cx.update(|window, cx| {
        let shared = cx.new(|cx| FolderSettingsView::new(ws.clone(), ItemPath::parse("shop").unwrap(), window, cx));
        cx.new(|cx| CollectionSettingsView::new(ws, "shop".into(), Some("Dev".into()), shared, window, cx))
    });
    (view, cx)
}

/// (name, waits for "Agents will be able to read this value.") of every row.
pub(super) fn rows(view: &Entity<CollectionSettingsView>, cx: &mut VisualTestContext) -> Vec<(String, bool)> {
    view.read_with(cx, |view, cx| view.editor.as_ref().unwrap().rows.iter().map(|row| (row.key.read(cx).value().to_string(), row.confirm_visible)).collect())
}

pub(super) fn value_of(view: &Entity<CollectionSettingsView>, name: &str, cx: &mut VisualTestContext) -> Entity<InputState> {
    view.read_with(cx, |view, cx| view.editor.as_ref().unwrap().rows.iter().find(|row| *row.key.read(cx).value() == *name).unwrap().value.clone())
}

/// A window that draws the settings.
pub(super) struct Shown(pub Entity<CollectionSettingsView>);

impl Render for Shown {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

fn id_of(view: &Entity<CollectionSettingsView>, name: &str, cx: &mut VisualTestContext) -> u64 {
    view.read_with(cx, |view, cx| view.editor.as_ref().unwrap().rows.iter().find(|row| *row.key.read(cx).value() == *name).unwrap().id)
}

#[gpui_kit::test]
fn typing_in_the_empty_row_makes_it_a_variable_and_another_row_appears(cx: &mut TestAppContext) {
    let ws = shop("empty-row");
    let (view, cx) = settings(&ws, cx);
    assert_eq!(rows(&view, cx).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["host", "token", ""]);
    let (key, value) = view.read_with(cx, |view, _| view.editor.as_ref().unwrap().rows.last().map(|row| (row.key.clone(), row.value.clone())).unwrap());
    cx.update(|window, cx| key.update(cx, |key, cx| key.insert("order", window, cx)));
    cx.run_until_parked();
    assert_eq!(rows(&view, cx).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["host", "token", "order", ""]);
    cx.update(|window, cx| value.update(cx, |value, cx| value.insert(TOKEN, window, cx)));
    cx.run_until_parked();
    view.update(cx, |view, cx| view.save_now(cx));
    let order = saved(&ws).into_iter().find(|var| var.key == "order").unwrap();
    assert!(order.secret && order.value == TOKEN, "a new variable is a secret until the user says otherwise");
    assert_eq!(saved(&ws).len(), 3, "the empty row is not saved");
}

#[gpui_kit::test]
fn a_secret_becomes_text_only_after_the_question(cx: &mut TestAppContext) {
    let ws = shop("type-change");
    let (view, cx) = settings(&ws, cx);
    let secret = |ws: &Workspace, name: &str| saved(ws).into_iter().find(|var| var.key == name).unwrap().secret;
    let (host, token) = (id_of(&view, "host", cx), id_of(&view, "token", cx));
    cx.update(|window, cx| view.update(cx, |view, cx| view.choose_type(token, VariableType::Text, window, cx)));
    assert!(secret(&ws, "token"), "it was only asked");
    assert!(rows(&view, cx).contains(&("token".into(), true)));
    // Another choice takes the question back.
    cx.update(|window, cx| view.update(cx, |view, cx| view.choose_type(token, VariableType::Secret, window, cx)));
    assert!(rows(&view, cx).contains(&("token".into(), false)));
    // Hiding needs no question.
    cx.update(|window, cx| view.update(cx, |view, cx| view.choose_type(host, VariableType::Secret, window, cx)));
    assert!(secret(&ws, "host"));
}

#[gpui_kit::test]
fn all_environments_stay_chosen_when_the_files_are_read_again(cx: &mut TestAppContext) {
    let ws = shop("all-environments");
    let (view, cx) = settings(&ws, cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.show(SettingsPart::Variables, window, cx);
            assert!(view.editor.is_none() && view.part() == SettingsPart::Environments);
            view.reload_if_changed(window, cx);
            assert!(view.editor.is_none(), "nothing jumps to an environment");
            view.show(SettingsPart::Environments, window, cx);
            assert_eq!(view.editor.as_ref().unwrap().name, "Dev");
            view.show(SettingsPart::Access, window, cx);
            assert_eq!(view.part(), SettingsPart::Access);
        });
    });
}

#[gpui_kit::test]
fn a_secret_too_short_to_protect_is_not_called_saved(cx: &mut TestAppContext) {
    let ws = shop("short-secret");
    let (view, cx) = settings(&ws, cx);
    let value = value_of(&view, "token", cx);
    cx.update(|window, cx| value.update(cx, |value, cx| value.replace_all("abc", window, cx)));
    cx.run_until_parked();
    view.update(cx, |view, cx| view.save_now(cx));
    view.read_with(cx, |view, cx| assert_eq!(view.save_state(cx), SaveState::Waiting));
    assert_eq!(saved(&ws)[1].value, TOKEN);
}
