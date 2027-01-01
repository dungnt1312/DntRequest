//! `ReqStudio.exe run ...`: hands the arguments to the core and leaves with its exit code, before the
//! single-instance lock and any window. `--profile` was taken out of them by `profile_start`.

use crate::saved_editor_panels::only_project;
use crate::ui_prefs::UiPrefs;
use req_core::app_paths::app_data_dir;
use req_core::command_line_run::run_from_command_line;

/// A release build is a GUI program and has no console of its own: what it prints goes to the one it
/// was started from. Output sent to a file or a pipe is left as it is.
#[cfg(windows)]
pub fn use_parent_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};
    // SAFETY: plain calls without pointers. Attaching fails when there already is a console (debug
    // builds) or the parent has none; then there is nothing to do.
    unsafe {
        let redirected = GetStdHandle(STD_OUTPUT_HANDLE).is_ok_and(|handle| !handle.is_invalid() && !handle.0.is_null());
        if !redirected {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
pub fn use_parent_console() {}

/// `args`: what follows `run`.
pub fn run(args: &[String]) -> ! {
    use_parent_console();
    let workspace = only_project(&UiPrefs::peek());
    let code = run_from_command_line(args, workspace.as_deref(), &app_data_dir(), &mut std::io::stdout(), &mut std::io::stderr());
    std::process::exit(code);
}
