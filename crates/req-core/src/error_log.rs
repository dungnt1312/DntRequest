//! `<data dir>/logs/app.log`: what went wrong in the app, for somebody who was not there. A release build has no console,
//! so without it nothing is left of an error. The file is plain text that people send around, so only texts of this
//! program get into it: the context is a `&'static str`, and of an error only its kind and numbers are written, never its
//! words, which may quote a value, an address or a path. The whole error goes to stderr, as before.
//! No tool, hook or option reads the file. `crash_record` writes what ends the app.

use crate::app_paths::now_ms;
use crate::dynamic_values::iso_timestamp;
use std::error::Error;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

const LOG_FILE: &str = "app.log";
/// The one before; an older one goes.
const ROTATED_FILE: &str = "app.1.log";
/// Made by a crash, taken away by the next start.
const CRASH_MARK: &str = "closed-unexpectedly";
const MAX_BYTES: u64 = 256 * 1024;
/// Errors from before the data folder is known.
const MAX_EARLY: usize = 20;

static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static EARLY: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn folder_of(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

/// From here on errors are written. Once per process; the command line never calls it, so it only has stderr.
pub fn start(data_dir: &Path, version: &str) {
    let folder = folder_of(data_dir);
    if std::fs::create_dir_all(&folder).is_err() || FOLDER.set(folder).is_err() {
        return;
    }
    let build = if cfg!(debug_assertions) { " (debug build)" } else { "" };
    append(&format!("DntRequest {version}{build} started, {}", windows_version()));
    let early = std::mem::take(&mut *EARLY.lock().unwrap_or_else(PoisonError::into_inner));
    early.iter().for_each(|text| append(text));
}

pub fn note(context: &'static str) {
    // Not `eprintln!`, which panics when nobody reads the pipe any more.
    let _ = writeln!(std::io::stderr(), "{context}");
    write_or_keep(context.to_string());
}

/// For an `anyhow::Error` pass `err.as_ref()`.
pub fn note_error(context: &'static str, error: &(dyn Error + 'static)) {
    let chain: Vec<String> = causes(error).map(ToString::to_string).collect();
    let _ = writeln!(std::io::stderr(), "{context}: {}", chain.join(": "));
    write_or_keep(format!("{context}{}", numbers_of(error)));
}

fn causes<'a>(error: &'a (dyn Error + 'static)) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(Some(error), |error| (*error).source())
}

/// What can be said about an error without its words.
fn numbers_of(error: &(dyn Error + 'static)) -> String {
    let known = causes(error).find_map(|cause| {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return Some(io.raw_os_error().map_or_else(|| format!("{:?}", io.kind()), |code| format!("{:?}, Windows error {code}", io.kind())));
        }
        if let Some(json) = cause.downcast_ref::<serde_json::Error>() {
            return Some(format!("JSON, line {} column {}", json.line(), json.column()));
        }
        cause.downcast_ref::<rusqlite::Error>()?.sqlite_error().map(|sqlite| format!("SQLite error {}", sqlite.extended_code))
    });
    known.map(|known| format!(" [{known}]")).unwrap_or_default()
}

fn write_or_keep(text: String) {
    if FOLDER.get().is_some() {
        return append(&text);
    }
    let mut early = EARLY.lock().unwrap_or_else(PoisonError::into_inner);
    if early.len() < MAX_EARLY {
        early.push(text);
    }
}

/// Best effort, and never waits: a panic may come from inside of it.
pub(crate) fn append(text: &str) {
    static ROTATING: Mutex<()> = Mutex::new(());
    let Some(file) = log_file() else { return };
    let full = || std::fs::metadata(&file).is_ok_and(|found| found.len() >= MAX_BYTES);
    if full()
        && let Ok(_turn) = ROTATING.try_lock()
        && full()
    {
        let _ = std::fs::rename(&file, file.with_file_name(ROTATED_FILE));
    }
    if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        // In one piece: another thread may be writing too.
        let _ = log.write_all(format!("{} {text}\n", iso_timestamp(now_ms())).as_bytes());
    }
}

pub(crate) fn log_file() -> Option<PathBuf> {
    FOLDER.get().map(|folder| folder.join(LOG_FILE))
}

pub(crate) fn crash_mark() -> Option<PathBuf> {
    FOLDER.get().map(|folder| folder.join(CRASH_MARK))
}

/// Whether the app of this data folder ended with a crash since this was last asked.
pub fn take_crash_mark(data_dir: &Path) -> bool {
    std::fs::remove_file(folder_of(data_dir).join(CRASH_MARK)).is_ok()
}

/// The user closed the app: a panic it got over was no crash.
pub fn ended_normally() {
    if let Some(mark) = crash_mark() {
        let _ = std::fs::remove_file(mark);
    }
}

/// Windows answers other questions about its version with what the manifest of the program says.
#[cfg(windows)]
fn windows_version() -> String {
    #[repr(C)]
    struct VersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut VersionInfo) -> i32;
    }
    let mut info = VersionInfo { size: size_of::<VersionInfo>() as u32, major: 0, minor: 0, build: 0, platform: 0, service_pack: [0; 128] };
    // SAFETY: the structure is the one of the documentation (OSVERSIONINFOW) and says its own size.
    unsafe { RtlGetVersion(&mut info) };
    format!("Windows {}.{}.{}", info.major, info.minor, info.build)
}

#[cfg(not(windows))]
fn windows_version() -> String {
    std::env::consts::OS.to_string()
}
