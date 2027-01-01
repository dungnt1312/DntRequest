//! What was typed in a variable and cannot be saved yet, when the file of its environment changes: by a command that is
//! saved, or by another program.

use super::super::settings_saved::SaveState;
use super::saving_tests::{retype, state};
use super::unsaved_rows_tests::{EMPTY, HOST, OTHER, SHORT, edit, outside, pairs, reload, shown, stored};
use super::view_tests::{settings, shop};
use gpui_kit::TestAppContext;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, VariableSource};
use req_core::workspace_store::Workspace;

#[gpui_kit::test]
fn it_outlives_a_command_that_is_saved_and_deleted(cx: &mut TestAppContext) {
    let ws = shop("kept-command");
    outside(&ws, "Dev", |variables| variables.push(EnvVar::new("azure", "")));
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    // What stands in the row of the command itself gives way to it.
    retype(&view, "azure", "xyz", cx);
    let id = view.read_with(cx, |view, _| view.editor.as_ref().unwrap().rows[2].id);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.open_command(id, window, cx);
            let program = view.command.as_ref().unwrap().program.clone();
            program.update(cx, |program, cx| program.replace_all(std::env::current_exe().unwrap().display().to_string(), window, cx));
            view.save_pressed(window, cx);
        })
    });
    cx.run_until_parked();
    let source = |ws: &Workspace| CollectionEnvironments::open(ws, "shop").unwrap().load("Dev").unwrap().variables[2].source;
    assert_eq!(source(&ws), VariableSource::Command);
    let kept = pairs(&[HOST, ("token", SHORT), ("azure", ""), EMPTY]);
    assert_eq!(shown(&view, cx), kept);
    assert_eq!(state(&view, cx), SaveState::Waiting);
    let id = view.read_with(cx, |view, _| view.editor.as_ref().unwrap().rows[2].id);
    cx.update(|window, cx| view.update(cx, |view, cx| view.remove_command(id, false, window, cx)));
    assert_eq!(source(&ws), VariableSource::Value);
    assert_eq!(shown(&view, cx), kept);
    assert_eq!(state(&view, cx), SaveState::Waiting);
}

#[gpui_kit::test]
fn rows_of_another_program_come_in_around_it(cx: &mut TestAppContext) {
    let ws = shop("kept-outside");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    outside(&ws, "Dev", |variables| {
        variables[0].value = "http://127.0.0.1".into();
        variables.push(EnvVar { secret: false, ..EnvVar::new("order", "7") });
    });
    reload(&view, cx);
    assert_eq!(shown(&view, cx), pairs(&[("host", "http://127.0.0.1"), ("token", SHORT), ("order", "7"), EMPTY]));
    assert_eq!(state(&view, cx), SaveState::Waiting);
    retype(&view, "token", OTHER, cx);
    assert_eq!(stored(&ws, "Dev"), pairs(&[("host", "http://127.0.0.1"), ("token", OTHER), ("order", "7")]));
}

#[gpui_kit::test]
fn a_newer_value_on_disk_is_never_replaced_by_it(cx: &mut TestAppContext) {
    let ws = shop("kept-conflict");
    let (view, cx) = settings(&ws, cx);
    let newer = |variables: &mut Vec<EnvVar>| variables[1].value = OTHER.into();
    let expected = pairs(&[HOST, ("token", OTHER), ("", SHORT), EMPTY]);
    retype(&view, "token", SHORT, cx);
    edit(&view, "Live", cx);
    outside(&ws, "Dev", newer);
    edit(&view, "Dev", cx);
    assert_eq!(shown(&view, cx), expected, "the new value in its row, the typed one below it without a name");
    assert_eq!(state(&view, cx), SaveState::Waiting);
    retype(&view, "host", "http://127.0.0.1", cx);
    assert_eq!(stored(&ws, "Dev"), pairs(&[("host", "http://127.0.0.1"), ("token", OTHER)]));
}

#[gpui_kit::test]
fn nor_is_one_that_changed_while_the_row_was_shown(cx: &mut TestAppContext) {
    let ws = shop("kept-conflict-shown");
    let (view, cx) = settings(&ws, cx);
    retype(&view, "token", SHORT, cx);
    outside(&ws, "Dev", |variables| variables[1].value = OTHER.into());
    // Before the app heard of it, the user goes on typing.
    retype(&view, "token", "xy", cx);
    assert_eq!(shown(&view, cx), pairs(&[HOST, ("token", OTHER), ("", "xy"), EMPTY]));
    assert_eq!(stored(&ws, "Dev")[1].1, OTHER);
}
