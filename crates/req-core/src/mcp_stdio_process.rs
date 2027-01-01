//! Starting and stopping the process of a stdio MCP server. On Windows `npx`, `uvx` and friends
//! are `.cmd` scripts: they are found on PATH and run through `cmd.exe` by the standard library,
//! which escapes the arguments for it (a hand-built `cmd /C` line would not).

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// The file a bare or extension-less command name stands for, and whether it is a batch script.
#[cfg(windows)]
fn resolve(command: &str, env: &BTreeMap<String, String>) -> (PathBuf, bool) {
    let is_batch = |p: &std::path::Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    let given = PathBuf::from(command);
    let own_path = env.iter().find(|(k, _)| k.eq_ignore_ascii_case("path")).map(|(_, v)| v.into());
    let dirs: Vec<PathBuf> = if given.components().count() > 1 {
        vec![PathBuf::new()]
    } else {
        own_path.or_else(|| std::env::var_os("PATH")).map(|path| std::env::split_paths(&path).collect()).unwrap_or_default()
    };
    let has_extension = ["exe", "cmd", "bat", "com"].iter().any(|x| given.extension().is_some_and(|e| e.eq_ignore_ascii_case(x)));
    let names: Vec<String> = if has_extension {
        vec![command.to_string()]
    } else {
        ["exe", "cmd", "bat"].iter().map(|x| format!("{command}.{x}")).collect()
    };
    let found = dirs.iter().flat_map(|dir| names.iter().map(move |name| dir.join(name))).find(|p| p.is_file());
    let program = found.unwrap_or(given);
    let batch = is_batch(&program);
    (program, batch)
}

#[cfg(not(windows))]
fn resolve(command: &str, _env: &BTreeMap<String, String>) -> (PathBuf, bool) {
    (PathBuf::from(command), false)
}

#[cfg(windows)]
pub(crate) fn hide_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn hide_window(_command: &mut Command) {}

/// Returns the child and whether it is a shell wrapping the real server.
pub(crate) fn spawn_server(command: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<(Child, bool)> {
    let (program, wrapped) = resolve(command, env);
    let mut process = Command::new(program);
    process.args(args).envs(env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    hide_window(&mut process);
    let child = process.spawn().with_context(|| format!("couldn't run the MCP server command \"{command}\""))?;
    Ok((child, wrapped))
}

/// A program of Windows by its whole path: a bare name is looked for beside the exe of the app first, where a download
/// could have left another one.
fn system_program(name: &str) -> PathBuf {
    let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    windows.join("System32").join(name)
}

/// Ends the shell and everything it started (killing the shell alone would leave the server).
pub(crate) fn kill_tree(pid: u32) {
    if cfg!(windows) {
        let mut taskkill = Command::new(system_program("taskkill.exe"));
        taskkill.args(["/T", "/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
        hide_window(&mut taskkill);
        // Failure only means the processes are already gone; the caller kills the child anyway.
        let _ = taskkill.status();
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn taskkill_is_the_one_of_windows() {
        let program = super::system_program("taskkill.exe");
        assert!(program.is_absolute() && program.is_file(), "{}", program.display());
    }
}
