//! DntRequest — personal desktop API client (Postman-like) on the GPUI shell taken from
//! TftCoaching (Lens tokens, UI primitives, caption buttons): collection tree, request tabs,
//! response viewer and an AI chat that works on the requests through tools and MCP servers.
// Release builds are a GUI app (no console window); debug builds keep the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action_summary_view;
mod ai_ready_gate;
mod app_assets;
mod app_commands;
mod app_header;
mod app_header_search;
mod app_root;
mod allow_host_question;
mod app_root_approvals;
mod app_root_actions;
mod app_root_agent_alerts;
mod app_root_agent_projects;
mod app_root_editor_panels;
mod app_root_monitor;
mod app_root_overlays;
mod app_root_panel_focus;
mod app_root_panel_resize;
mod app_root_panel_split_and_close;
mod app_root_panel_tree_view;
mod app_root_settings;
mod app_root_sibling_panels;
mod app_root_tab_moves;
mod app_root_tree_drawer;
mod app_root_workspaces;
mod app_shortcuts;
mod approvals_view;
mod app_update_other_windows;
mod app_update_ui;
mod chat_sidebar;
mod command_line;
mod cheat_sheet;
#[allow(dead_code)]
mod design_tokens;
mod editor_panels;
mod error_reports;
mod hook_review_box;
mod mcp_manager_view;
mod mcp_runtime;
mod monitor_view;
mod offscreen_capture_mode;
mod open_projects;
mod panel_area_fit;
mod panel_drop_areas;
mod profiles;
mod project_picker_menu;
mod request_log_service;
mod schedule_service;
mod saved_editor_panels;
mod send_question_key_guard;
mod send_question_keys;
mod send_question_prompt;
mod send_question_queue;
mod send_question_rows;
mod send_question_run_rows;
mod send_question_wait;
mod quick_open;
mod settings_view;
mod shell;
mod single_instance_guard;
mod system_dll_search;
#[cfg(test)]
mod test_profile;
#[allow(dead_code)]
mod ui;
mod ui_prefs;
mod unanswered_question_notes;
mod window_behavior;
mod workbench;

use app_root::AppRoot;
use gpui_kit::component::theme::ThemeMode;
use gpui_kit::*;

/// Chats saved by earlier versions may hold a secret the user typed. Does something at one start only.
fn clean_saved_chats() {
    let workspace = req_core::workspace_store::Workspace::open(ui_prefs::UiPrefs::load().workspace_dir()).ok();
    if let Err(err) = req_core::chat_history_cleaning::clean_saved_chats(workspace.as_ref()) {
        req_core::error_log::note_error("couldn't clean the saved chats", err.as_ref());
    }
}

fn main() {
    system_dll_search::leave_out_the_exe_folder();
    // Self-update health probe: before the single-instance lock and any window.
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--self-check") {
        app_update_ui::run_self_check();
    }
    // Before anything is read: which data this process works with.
    if let Some(args) = profiles::profile_start::decide() {
        command_line::run(&args);
    }
    single_instance_guard::ensure_single_instance();
    error_reports::start();
    if let Some(key) = req_core::data_root::DataRoot::current().profile() {
        profiles::profile_taskbar::identify_process(&key);
    }
    // Raw response bodies must not outlive the run that received them.
    std::thread::spawn(req_core::response_body_reader::remove_stale_body_files);
    std::thread::spawn(clean_saved_chats);
    gpui_kit::application().with_assets(app_assets::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        app_shortcuts::bind_keys(cx);
        ui::ui_toast::init(cx);
        error_reports::watch_quit(cx);
        profiles::profiles_state::init(cx);
        request_log_service::init(cx);
        send_question_queue::init(cx);
        schedule_service::init(cx);
        mcp_runtime::init(cx);
        let prefs = ui_prefs::UiPrefs::load();
        // Reopen where it was left (ignoring absurd sizes); otherwise centered 1280×820.
        let bounds = match prefs.window {
            Some([x, y, w, h]) if w >= 760. && h >= 520. => Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
            _ => Bounds::centered(None, size(px(1280.), px(820.)), cx),
        };
        let remembered_dark = prefs.dark;
        // Screenshot runs (`REQ_STUDIO_CAPTURE=1`) stay hidden + unfocused until shown off-screen below.
        let capture = offscreen_capture_mode::enabled();
        let options = WindowOptions {
            show: !capture,
            focus: !capture,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(760.), px(520.))),
            titlebar: Some(TitlebarOptions { title: Some(single_instance_guard::APP_TITLE.into()), appears_transparent: true, traffic_light_position: None }),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            let dark = !design_tokens::THEME_SWITCH_ENABLED || remembered_dark.unwrap_or_else(|| matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark));
            design_tokens::apply_app_theme(if dark { ThemeMode::Dark } else { ThemeMode::Light }, cx);
            profiles::identify_main_window(window, cx);
            let root = cx.new(|cx| AppRoot::new(window, cx));
            // After a self-update: the previous exe (`<exe>.old`) is only deleted once this build
            // got as far as opening its window, so a build that crashes earlier can be rolled back by hand.
            if let Ok(exe) = std::env::current_exe() {
                app_update_other_windows::clean_up(&exe);
            }
            if capture {
                offscreen_capture_mode::show_offscreen(window);
            }
            root
        });
        cx.spawn(async move |_| {
            if let Err(err) = opened.await {
                req_core::error_log::note_error("couldn't open the window", err.as_ref());
            }
        })
        .detach();
    });
}
