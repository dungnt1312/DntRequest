//! Wires the command registry (`app_commands`) to the window: key bindings at start-up and one
//! handler per command on the root element. Tab and request commands are ignored while a window or
//! overlay covers the tabs.

use crate::app_commands::actions::*;
use crate::app_commands::{self, ROOT_CONTEXT};
use crate::app_root::AppRoot;
use crate::workbench::{CopyAs, Section, Workbench};
use gpui_kit::*;
use req_core::editor_panel_layout::SplitAxis;

pub fn bind_keys(cx: &mut App) {
    crate::ui::ui_context_menu::bind_keys(cx);
    app_commands::bind_widget_keys(cx);
    app_commands::bind_command_keys(cx);
}

/// A command of the app itself.
fn app<A: Action>(root: Stateful<Div>, cx: &mut Context<AppRoot>, run: impl Fn(&mut AppRoot, &mut Window, &mut Context<AppRoot>) + 'static) -> Stateful<Div> {
    root.on_action(cx.listener(move |r, _: &A, window, cx| run(r, window, cx)))
}

/// A command on the tabs or the open request.
fn tabs<A: Action>(root: Stateful<Div>, cx: &mut Context<AppRoot>, run: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static) -> Stateful<Div> {
    app::<A>(root, cx, move |r, window, cx| {
        if r.tabs_reachable(cx) {
            r.workbench().update(cx, |w, cx| run(w, window, cx));
        }
    })
}

/// A command on the panels, ignored like those on tabs.
fn panels<A: Action>(root: Stateful<Div>, cx: &mut Context<AppRoot>, run: impl Fn(&mut AppRoot, &mut Window, &mut Context<AppRoot>) + 'static) -> Stateful<Div> {
    app::<A>(root, cx, move |r, window, cx| {
        if r.tabs_reachable(cx) {
            run(r, window, cx);
        }
    })
}

/// Wires every command onto the root element.
pub fn on_root_actions(root: Stateful<Div>, cx: &mut Context<AppRoot>) -> Stateful<Div> {
    let root = root.key_context(ROOT_CONTEXT);
    let root = tabs::<SendRequest>(root, cx, |w, window, cx| w.send_active_tab(window, cx));
    let root = tabs::<SaveRequest>(root, cx, |w, window, cx| w.save_active_tab(window, cx));
    let root = tabs::<SaveRequestAs>(root, cx, |w, window, cx| w.save_active_tab_as(window, cx));
    let root = tabs::<SaveAll>(root, cx, |w, window, cx| w.save_all_tabs(window, cx));
    let root = tabs::<NewRequest>(root, cx, |w, window, cx| w.open_draft(req_core::request_model::RequestDoc::new_inheriting(), window, cx));
    let root = tabs::<CopyAsCurl>(root, cx, |w, _, cx| w.copy_active_as_curl(cx));
    let root = tabs::<CopyAsCode>(root, cx, |w, window, cx| w.open_copy_as_code(window, cx));
    let root = tabs::<ImportRequest>(root, cx, |w, window, cx| w.open_import(window, cx));
    let root = tabs::<FocusUrl>(root, cx, |w, window, cx| w.focus_url(window, cx));
    let root = tabs::<ShowParams>(root, cx, |w, window, cx| w.show_section(Section::Params, window, cx));
    let root = tabs::<ShowHeaders>(root, cx, |w, window, cx| w.show_section(Section::Headers, window, cx));
    let root = tabs::<ShowAuth>(root, cx, |w, window, cx| w.show_section(Section::Auth, window, cx));
    let root = tabs::<ShowBody>(root, cx, |w, window, cx| w.show_section(Section::Body, window, cx));
    let root = tabs::<ShowDocs>(root, cx, |w, window, cx| w.show_section(Section::Docs, window, cx));
    let root = tabs::<ShowRequestSettings>(root, cx, |w, window, cx| w.show_section(Section::Settings, window, cx));
    let root = tabs::<ShowCaptures>(root, cx, |w, window, cx| w.show_section(Section::Captures, window, cx));
    let root = tabs::<ShowAssertions>(root, cx, |w, window, cx| w.show_section(Section::Assertions, window, cx));
    let root = tabs::<ShowHooks>(root, cx, |w, window, cx| w.show_section(Section::Hooks, window, cx));
    let root = tabs::<RunFolder>(root, cx, |w, window, cx| w.open_run_of_current(window, cx));
    let root = tabs::<FormatBody>(root, cx, |w, window, cx| w.format_body(window, cx));
    let root = tabs::<UndoEdit>(root, cx, |w, window, cx| w.undo_edit(true, window, cx));
    let root = tabs::<RedoEdit>(root, cx, |w, window, cx| w.undo_edit(false, window, cx));
    let root = tabs::<ToggleLayout>(root, cx, |w, _, cx| w.toggle_layout(cx));
    let root = app::<CloseTab>(root, cx, |r, _, cx| {
        // A second press answers the "close unsaved tab?" question.
        let covered = r.settings_open || r.overlay.is_some();
        if !covered && !r.workbench().update(cx, |w, cx| w.confirm_pending_close(cx)) && r.tabs_reachable(cx) {
            r.workbench().update(cx, |w, cx| w.close_active_tab(cx));
        }
    });
    let root = tabs::<ReopenClosedTab>(root, cx, |w, window, cx| w.reopen_closed_tab(window, cx));
    let root = tabs::<NextTab>(root, cx, |w, window, cx| w.cycle_tab(1, window, cx));
    let root = tabs::<PreviousTab>(root, cx, |w, window, cx| w.cycle_tab(-1, window, cx));
    let root = tabs::<GoToTab1>(root, cx, |w, window, cx| w.go_to_tab(0, window, cx));
    let root = tabs::<GoToTab2>(root, cx, |w, window, cx| w.go_to_tab(1, window, cx));
    let root = tabs::<GoToTab3>(root, cx, |w, window, cx| w.go_to_tab(2, window, cx));
    let root = tabs::<GoToTab4>(root, cx, |w, window, cx| w.go_to_tab(3, window, cx));
    let root = tabs::<GoToTab5>(root, cx, |w, window, cx| w.go_to_tab(4, window, cx));
    let root = tabs::<GoToTab6>(root, cx, |w, window, cx| w.go_to_tab(5, window, cx));
    let root = tabs::<GoToTab7>(root, cx, |w, window, cx| w.go_to_tab(6, window, cx));
    let root = tabs::<GoToTab8>(root, cx, |w, window, cx| w.go_to_tab(7, window, cx));
    let root = tabs::<GoToLastTab>(root, cx, |w, window, cx| w.go_to_tab(usize::MAX, window, cx));
    let root = panels::<SplitRight>(root, cx, |r, window, cx| r.split_panel(r.panels.focused_id(), SplitAxis::Row, false, window, cx));
    let root = panels::<SplitDown>(root, cx, |r, window, cx| r.split_panel(r.panels.focused_id(), SplitAxis::Column, false, window, cx));
    let root = panels::<MoveTabToNextPanel>(root, cx, |r, window, cx| r.move_tab_to_next_panel(window, cx));
    let root = panels::<ClosePanel>(root, cx, |r, window, cx| r.close_focused_panel(window, cx));
    let root = app::<FocusPanel1>(root, cx, |r, window, cx| r.go_to_panel(0, window, cx));
    let root = app::<FocusPanel2>(root, cx, |r, window, cx| r.go_to_panel(1, window, cx));
    let root = app::<FocusPanel3>(root, cx, |r, window, cx| r.go_to_panel(2, window, cx));
    let root = tabs::<FilterResponse>(root, cx, |w, window, cx| w.focus_response_filter(window, cx));
    let root = tabs::<ToggleTreeView>(root, cx, |w, window, cx| w.toggle_response_tree(window, cx));
    let root = tabs::<ToggleWordWrap>(root, cx, |w, window, cx| w.on_response(window, cx, |p, window, cx| p.toggle_wrap(window, cx)));
    let root = tabs::<ToggleLineNumbers>(root, cx, |w, window, cx| w.on_response(window, cx, |p, window, cx| p.toggle_line_numbers(window, cx)));
    let root = tabs::<ResponseHistory>(root, cx, |w, window, cx| w.on_response(window, cx, |p, _, cx| p.open_history(cx)));
    let root = tabs::<SaveAsExample>(root, cx, |w, window, cx| w.on_response(window, cx, |p, window, cx| p.ask_example_name(window, cx)));
    let root = tabs::<CopyResponseBody>(root, cx, |w, window, cx| w.on_response(window, cx, |p, _, cx| p.copy_as(CopyAs::Body, cx)));
    let root = tabs::<CopySentAsCurl>(root, cx, |w, window, cx| w.on_response(window, cx, |p, _, cx| p.copy_as(CopyAs::Curl, cx)));
    let root = tabs::<CopyAsMarkdown>(root, cx, |w, window, cx| w.on_response(window, cx, |p, _, cx| p.copy_as(CopyAs::Markdown, cx)));
    let root = tabs::<FindInTab>(root, cx, |w, window, cx| w.find_in_tab(window, cx));
    let root = tabs::<FindNext>(root, cx, |w, window, cx| w.find_step(true, window, cx));
    let root = tabs::<FindPrevious>(root, cx, |w, window, cx| w.find_step(false, window, cx));
    let root = tabs::<EditEnvironments>(root, cx, |w, window, cx| w.open_environments(window, cx));
    let root = app::<QuickOpen>(root, cx, |r, window, cx| r.toggle_quick_open("", window, cx));
    let root = app::<CommandPalette>(root, cx, |r, window, cx| r.toggle_quick_open(">", window, cx));
    let root = app::<SwitchEnvironment>(root, cx, |r, window, cx| r.toggle_quick_open("#", window, cx));
    let root = app::<ShowShortcuts>(root, cx, |r, window, cx| r.toggle_cheat_sheet(window, cx));
    let root = app::<SearchWorkspace>(root, cx, |r, window, cx| r.show_workspace_search(window, cx));
    let root = app::<FocusTreeFilter>(root, cx, |r, window, cx| r.focus_tree_filter(window, cx));
    let root = app::<OpenWorkspace>(root, cx, |r, window, cx| r.pick_project_folder(r.panels.focused_id(), window, cx));
    let root = app::<ToggleSidebar>(root, cx, |r, window, cx| r.toggle_sidebar(window, cx));
    let root = app::<ToggleChat>(root, cx, |r, window, cx| r.toggle_chat(window, cx));
    let root = app::<TogglePin>(root, cx, |r, window, cx| r.toggle_pin(window, cx));
    let root = app::<ToggleTheme>(root, cx, |r, window, cx| r.toggle_theme(window, cx));
    let root = app::<OpenMonitor>(root, cx, |r, window, cx| r.toggle_monitor(window, cx));
    let root = app::<OpenApprovals>(root, cx, |r, window, cx| r.toggle_approvals(window, cx));
    let root = app::<OpenSettings>(root, cx, |r, window, cx| r.toggle_settings(window, cx));
    let root = app::<ManageProfiles>(root, cx, |r, window, cx| r.open_settings(crate::settings_view::SettingsSection::Profiles, window, cx));
    let root = app::<NewProfile>(root, cx, |r, window, cx| r.on_profile_request(&crate::profiles::profile_actions::ProfileRequest::New, window, cx));
    let root = app::<NewCollection>(root, cx, |r, window, cx| r.new_collection(window, cx));
    // The tree handles these itself while it has the keyboard; from the palette they arrive here.
    let root = app::<RenameItem>(root, cx, |r, window, cx| r.with_tree(window, cx, |t, window, cx| t.rename_selected(window, cx)));
    let root = app::<DuplicateItem>(root, cx, |r, window, cx| r.with_tree(window, cx, |t, _, cx| t.duplicate_selected(cx)));
    let root = app::<DeleteItem>(root, cx, |r, window, cx| r.with_tree(window, cx, |t, _, cx| t.delete_selected(cx)));
    app::<CloseOverlays>(root, cx, |r, window, cx| r.close_top_layer(window, cx))
}
