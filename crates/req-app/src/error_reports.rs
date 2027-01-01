//! The app's side of the error log (`req_core::error_log`): switched on at start, and what the user is told after a crash
//! or when a settings file was damaged, locked or gone.

use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::app_paths::app_data_dir;
use req_core::damaged_file_keeper::remove_old_damaged_files;
use req_core::settings_file_recovery::{SettingsNotice, SettingsProblem, take_settings_notices};
use req_core::{crash_record, error_log};
use std::path::PathBuf;
use std::time::Duration;

const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// Call on the main thread, once it is sure that this process shows a window.
pub fn start() {
    error_log::start(&app_data_dir(), env!("CARGO_PKG_VERSION"));
    crash_record::install();
    remove_old_damaged_files(&app_data_dir());
}

/// A panic the app got over is no crash once it is closed as usual.
pub fn watch_quit(cx: &mut App) {
    cx.on_app_quit(|_| {
        error_log::ended_normally();
        async {}
    })
    .detach();
}

pub fn log_folder() -> PathBuf {
    error_log::folder_of(&app_data_dir())
}

/// A crash is told once. Settings are read again later and by other threads, so their notices are looked for as long as
/// the app runs.
pub fn tell_and_watch(cx: &mut App) {
    if error_log::take_crash_mark(&app_data_dir()) {
        let toast = Toast::info("DntRequest closed unexpectedly last time.").lasting(Duration::from_secs(30));
        ui_toast::show(toast.action("Open log folder", |_, cx| cx.open_with_system(&log_folder())), cx);
    }
    show_notices(cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(LOOK_AGAIN).await;
            cx.update(show_notices);
        }
    })
    .detach();
}

fn show_notices(cx: &mut App) {
    for notice in take_settings_notices() {
        // An error stays until it is closed: rights may be different now.
        ui_toast::show(Toast::error(notice_text(&notice)), cx);
    }
}

fn notice_text(notice: &SettingsNotice) -> String {
    let name = |path: &std::path::Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let file = name(&notice.file);
    let (what, lost) = match file.as_str() {
        "ui-prefs.json" => ("The settings file", "The settings are back to the defaults, and MCP agents may do nothing until you allow it in Settings > Permissions."),
        "chat-preferences.json" => ("The settings file of the AI chat", "Changes of the chat now wait for your review; you can switch that off in Settings > Permissions."),
        "mcp-servers.json" => ("The list of MCP connections", "The list is empty now."),
        "llm-settings.json" => ("The file with the AI provider", "Enter the provider and its key again in Settings > AI chat."),
        _ => ("A settings file", "Its settings are back to the defaults."),
    };
    let problem = match notice.problem {
        SettingsProblem::Damaged => "was damaged",
        SettingsProblem::Locked => "could not be read; another program may be using it",
        SettingsProblem::Missing => "was missing",
    };
    let mut text = format!("{what} ({file}) {problem}. ");
    // While nothing is saved, doing it again in Settings is no help.
    text += match (notice.from_copy, notice.saving_stopped) {
        (true, _) => "The last good copy is used.",
        (false, false) => lost,
        (false, true) => "The most restrictive settings are used for now.",
    };
    if let Some(kept) = &notice.kept_as {
        text += &format!(" The damaged file is kept as {} in the data folder for 30 days.", name(kept));
    }
    if notice.saving_stopped {
        text += " Changes to these settings are not saved until you restart DntRequest.";
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{LOOK_AGAIN, notice_text, tell_and_watch};
    use crate::ui::ui_toast;
    use req_core::app_paths::app_data_dir;
    use req_core::settings_file_recovery::SettingsProblem::{self, Damaged, Locked, Missing};
    use req_core::settings_file_recovery::{SettingsNotice, load_settings};

    #[test]
    fn a_notice_says_what_happened_and_what_is_used_now() {
        let notice = |file: &str, problem: SettingsProblem, from_copy, kept: Option<&str>, saving_stopped| notice_text(&SettingsNotice { file: format!("C:/data/{file}").into(), problem, from_copy, kept_as: kept.map(Into::into), saving_stopped });
        assert_eq!(
            notice("ui-prefs.json", Damaged, true, Some("C:/data/ui-prefs.damaged-5.json"), false),
            "The settings file (ui-prefs.json) was damaged. The last good copy is used. The damaged file is kept as ui-prefs.damaged-5.json in the data folder for 30 days."
        );
        assert_eq!(
            notice("ui-prefs.json", Missing, false, None, false),
            "The settings file (ui-prefs.json) was missing. The settings are back to the defaults, and MCP agents may do nothing until you allow it in Settings > Permissions."
        );
        let stopped = "Changes to these settings are not saved until you restart DntRequest.";
        assert_eq!(notice("mcp-servers.json", Locked, true, None, true), format!("The list of MCP connections (mcp-servers.json) could not be read; another program may be using it. The last good copy is used. {stopped}"));
        assert_eq!(notice("ui-prefs.json", Locked, false, None, true), format!("The settings file (ui-prefs.json) could not be read; another program may be using it. The most restrictive settings are used for now. {stopped}"));
        assert!(notice("llm-settings.json", Damaged, true, None, true).ends_with(stopped), "also when the damaged file could not be kept");
    }

    #[gpui_kit::test]
    fn what_happens_while_the_app_runs_is_told_too(cx: &mut gpui_kit::TestAppContext) {
        let cx = crate::test_profile::window(cx);
        cx.update(|_, cx| tell_and_watch(cx));
        let file = app_data_dir().join("told-later.json");
        std::fs::create_dir_all(app_data_dir()).unwrap();
        std::fs::write(&file, "broken").unwrap();
        assert_eq!(load_settings(&file, || 7), Some(7));
        cx.executor().advance_clock(LOOK_AGAIN * 2);
        cx.run_until_parked();
        let shown = cx.update(|_, cx| ui_toast::shown_texts(cx));
        assert_eq!(shown.iter().filter(|text| text.contains("(told-later.json) was damaged")).count(), 1, "{shown:?}");
    }
}
