//! Runs the command of a command secret once: no shell, fixed arguments, nothing on stdin, a time limit for the whole
//! process tree. Nothing of a request or a variable gets here.

use crate::command_secret::{CommandError, CommandFailure, CommandSecret};
use crate::command_secret_folder::RunFolder;
use crate::command_secret_program::ensure_unchanged;
use crate::mcp_stdio_process::{hide_window, kill_tree};
use crate::workspace_store::Workspace;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 64 * 1024;
const MAX_STDERR: usize = 2 * 1024;
const POLL: Duration = Duration::from_millis(15);
/// How often nothing new may come after the program ended until its output counts as complete: something it left running
/// may hold it open for hours. Counted in looks, not in time, so that a computer that stood still does not cut a value.
const QUIET_LOOKS: u32 = 35;
/// The same while there is no output at all.
const EMPTY_LOOKS: u32 = 200;
/// The app's own settings, tokens included.
const OWN_VARIABLES: &str = "REQ_STUDIO_";

#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    /// More came than is kept.
    cut: bool,
    done: bool,
}

/// A stream read on a thread of its own, so that a full pipe never blocks the command.
#[derive(Clone, Default)]
struct Pipe(Arc<Mutex<Output>>);

impl Pipe {
    fn with<T>(&self, use_it: impl FnOnce(&mut Output) -> T) -> T {
        use_it(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Keeps at most `limit` bytes: the last ones with `end`, else the first ones.
    fn read(mut stream: impl Read + Send + 'static, limit: usize, end: bool) -> Self {
        let pipe = Self::default();
        let filled = pipe.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(count @ 1..) = stream.read(&mut chunk) {
                filled.with(|read| {
                    read.bytes.extend_from_slice(&chunk[..count]);
                    let surplus = read.bytes.len().saturating_sub(limit);
                    read.cut |= surplus > 0;
                    if end { drop(read.bytes.drain(..surplus)) } else { read.bytes.truncate(limit) }
                });
            }
            filled.with(|read| read.done = true);
        });
        pipe
    }

    /// Waits for the rest of the output of a program that has ended, unless `stop` says why not.
    fn wait_for_the_rest(&self, stop: impl Fn() -> Option<CommandError>) -> Result<(), CommandError> {
        let (mut quiet, mut known) = (0, 0);
        loop {
            let (done, length) = self.with(|read| (read.done || read.cut, read.bytes.len()));
            if done || quiet >= if length == 0 { EMPTY_LOOKS } else { QUIET_LOOKS } {
                return Ok(());
            }
            if let Some(reason) = stop() {
                return Err(reason);
            }
            quiet = if length == known { quiet + 1 } else { 0 };
            known = length;
            std::thread::sleep(POLL);
        }
    }
}

fn end(child: &mut Child) {
    kill_tree(child.id());
    // Fails when it is gone already.
    let _ = child.kill();
    let _ = child.wait();
}

fn command_of(command: &CommandSecret, folder: &Path) -> Command {
    let mut process = Command::new(&command.resolved);
    process.args(&command.arguments).current_dir(folder);
    process.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().to_ascii_uppercase().starts_with(OWN_VARIABLES)) {
        process.env_remove(name);
    }
    // A batch file finds no program in the working folder by its bare name either.
    process.env("NoDefaultCurrentDirectoryInExePath", "1");
    hide_window(&mut process);
    process
}

/// Blocks until there is a value or a reason why there is none. `cancel` ends the command and all it started.
pub fn run_command(command: &CommandSecret, ws: &Workspace, cancel: &AtomicBool) -> Result<String, CommandFailure> {
    ensure_unchanged(command, ws)?;
    let folder = RunFolder::open(command, ws).map_err(|_| CommandError::NotFound)?;
    let mut child = command_of(command, folder.path()).spawn().map_err(|error| match error.kind() {
        ErrorKind::InvalidInput => CommandError::UnsafeForBatch,
        ErrorKind::NotFound => CommandError::NotFound,
        _ => CommandError::Failed { code: None },
    })?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        end(&mut child);
        return Err(CommandError::Failed { code: None }.into());
    };
    let (stdout, stderr) = (Pipe::read(stdout, MAX_OUTPUT, false), Pipe::read(stderr, MAX_STDERR, true));
    let failure = |error| CommandFailure { error, stderr: stderr.with(|read| String::from_utf8_lossy(&read.bytes).into_owned()) };
    let deadline = Instant::now() + Duration::from_secs(command.time_limit_seconds.into());
    let stop = || {
        if cancel.load(Ordering::SeqCst) {
            Some(CommandError::Cancelled)
        } else if stdout.with(|read| read.cut) {
            Some(CommandError::TooLong)
        } else if Instant::now() >= deadline {
            Some(CommandError::TimedOut { seconds: command.time_limit_seconds })
        } else {
            None
        }
    };
    let status = loop {
        if let Some(error) = stop() {
            end(&mut child);
            return Err(failure(error));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(POLL),
            Err(_) => {
                end(&mut child);
                return Err(failure(CommandError::Failed { code: None }));
            }
        }
    };
    // Only one of them is of use: the value, or what went wrong.
    if status.success() {
        stdout.wait_for_the_rest(stop).map_err(failure)?;
    } else {
        let read = stderr.wait_for_the_rest(stop);
        if read == Err(CommandError::Cancelled) {
            return Err(failure(CommandError::Cancelled));
        }
        return Err(failure(CommandError::Failed { code: status.code() }));
    }
    if stdout.with(|read| read.cut) {
        return Err(failure(CommandError::TooLong));
    }
    let output = stdout.with(|read| std::mem::take(&mut read.bytes));
    command.value_of(&output).map_err(failure)
}
