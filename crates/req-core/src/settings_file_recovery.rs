//! Reading and writing a settings file that holds rights or work of the user. Only when there never was one do the defaults
//! count; one that is damaged, locked or gone never does. Beside `x.json`: `x.last-good.json`, the same content as of the
//! last save, and for at most 30 days up to three `x.damaged-<time>.json` (`damaged_file_keeper`).
//! - Damaged: the copy takes its place. - Gone: so too; to start anew both files are deleted.
//! - Locked: the copy is used if it is as new as the file. Until the app is restarted nothing is saved and the file is not
//!   read again, so what is in use instead can never replace the real settings, nor change without a word.
//! - No usable copy: what the caller says for that, the most restrictive choice for every right.
//! One lock for all of it, so any thread may load at any time and the first one repairs for everybody.

use crate::app_paths::{write_file_atomic, write_file_atomic_unflushed};
use crate::damaged_file_keeper::keep_damaged;
use crate::error_log;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A virus scanner or a backup holds a file for a moment only.
const READ_TRIES: usize = 5;
const READ_PAUSE: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsProblem {
    Damaged,
    /// It is there and may be good, but could not be read.
    Locked,
    /// Only its copy is there.
    Missing,
}

/// What the user has to be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsNotice {
    pub file: PathBuf,
    pub problem: SettingsProblem,
    /// The last good copy is in use; otherwise the most restrictive choice.
    pub from_copy: bool,
    /// Where the damaged file is now.
    pub kept_as: Option<PathBuf>,
    /// Nothing is saved to this file until a restart.
    pub saving_stopped: bool,
}

struct State {
    told: Vec<SettingsNotice>,
    notices: Vec<SettingsNotice>,
    /// What is in use, as JSON, instead of a file that must not be written until a restart.
    frozen: BTreeMap<PathBuf, Vec<u8>>,
}

static STATE: Mutex<State> = Mutex::new(State { told: Vec::new(), notices: Vec::new(), frozen: BTreeMap::new() });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    /// The same thing once: a repair that fails is tried again with every load.
    fn tell(&mut self, notice: SettingsNotice) {
        if self.told.contains(&notice) {
            return;
        }
        error_log::note(match notice.problem {
            SettingsProblem::Damaged => "a settings file was damaged",
            SettingsProblem::Locked => "a settings file could not be read; nothing is saved to it until a restart",
            SettingsProblem::Missing => "a settings file was missing, but not its copy",
        });
        error_log::note(if notice.from_copy { "the last good copy of the settings is in use" } else { "the most restrictive settings are in use" });
        self.told.push(notice.clone());
        self.notices.push(notice);
    }
}

/// Each notice is given out once.
pub fn take_settings_notices() -> Vec<SettingsNotice> {
    std::mem::take(&mut state().notices)
}

/// `None`: there is neither the file nor a copy. `if_lost` is asked when there is something but nothing of it can be used.
pub fn load_settings<T: Serialize + DeserializeOwned>(file: &Path, if_lost: impl FnOnce() -> T) -> Option<T> {
    let mut state = state();
    if let Some(in_use) = state.frozen.get(file) {
        return Some(parse(in_use).unwrap_or_else(if_lost));
    }
    let (problem, copy, kept_as, saving_stopped) = match read_patiently(file) {
        Ok(bytes) => {
            if let Some(good) = parse::<T>(&bytes) {
                renew_copy(file, &good);
                return Some(good);
            }
            let kept = keep_damaged(file, &bytes).ok();
            // Not kept: the damaged file is the only one of its kind then.
            let stop = kept.is_none();
            (SettingsProblem::Damaged, read_copy(file), kept, stop)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => match read_patiently(&copy_of(file)) {
            Ok(copy) => (SettingsProblem::Missing, parse(&copy), None, false),
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            // The copy may be good, and a save would replace it.
            Err(_) => (SettingsProblem::Missing, None, None, true),
        },
        Err(_) => (SettingsProblem::Locked, copy_is_current(file).then(|| read_copy(file)).flatten(), None, true),
    };
    let from_copy = copy.is_some();
    let value = copy.unwrap_or_else(if_lost);
    if saving_stopped {
        state.frozen.insert(file.to_path_buf(), serde_json::to_vec(&value).unwrap_or_default());
    } else {
        // So that the next one who asks finds a good file.
        let _ = write_both(file, &value);
    }
    state.tell(SettingsNotice { file: file.to_path_buf(), problem, from_copy, kept_as, saving_stopped });
    Some(value)
}

/// The same for the command line: it changes no file, and the app is the one that tells the user.
pub fn peek_settings<T: DeserializeOwned>(file: &Path, if_lost: impl FnOnce() -> T) -> Option<T> {
    let missing = |read: &std::io::Result<Vec<u8>>| matches!(read, Err(error) if error.kind() == ErrorKind::NotFound);
    let found = read_patiently(file);
    if let Some(good) = found.as_ref().ok().and_then(|bytes| parse(bytes)) {
        return Some(good);
    }
    let copy = read_patiently(&copy_of(file));
    if missing(&found) && missing(&copy) {
        return None;
    }
    let usable = found.is_ok() || missing(&found) || copy_is_current(file);
    Some(copy.ok().filter(|_| usable).and_then(|bytes| parse(&bytes)).unwrap_or_else(if_lost))
}

pub fn save_settings<T: Serialize>(file: &Path, value: &T) -> Result<()> {
    let state = state();
    ensure!(!state.frozen.contains_key(file), "{} could not be read, so changes are not saved to it until you restart the app.", name_of(file));
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    write_both(file, value)
}

fn write_both<T: Serialize>(file: &Path, value: &T) -> Result<()> {
    write_file_atomic(file, &serde_json::to_vec_pretty(value)?).with_context(|| format!("couldn't write {}", name_of(file)))?;
    renew_copy(file, value);
    Ok(())
}

/// Not flushed: what a power cut does to the copy is put right at the next start, from the file that was.
fn renew_copy<T: Serialize>(file: &Path, value: &T) {
    let copy = copy_of(file);
    let Ok(bytes) = serde_json::to_vec_pretty(value) else { return };
    if copy_is_current(file) && std::fs::read(&copy).is_ok_and(|old| old == bytes) {
        return;
    }
    if write_file_atomic_unflushed(&copy, &bytes).is_err() {
        // An older one may allow what the user has forbidden since.
        let _ = std::fs::remove_file(&copy);
    }
}

/// The copy is always written after the file. The times can be read while the file is locked.
fn copy_is_current(file: &Path) -> bool {
    let changed = |path: &Path| std::fs::metadata(path).and_then(|found| found.modified()).ok();
    matches!((changed(&copy_of(file)), changed(file)), (Some(copy), Some(file)) if copy >= file)
}

fn read_patiently(file: &Path) -> std::io::Result<Vec<u8>> {
    for _ in 1..READ_TRIES {
        match std::fs::read(file) {
            Err(error) if error.kind() != ErrorKind::NotFound => std::thread::sleep(READ_PAUSE),
            read => return read,
        }
    }
    std::fs::read(file)
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()
}

fn read_copy<T: DeserializeOwned>(file: &Path) -> Option<T> {
    parse(&read_patiently(&copy_of(file)).ok()?)
}

fn name_of(file: &Path) -> String {
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn copy_of(file: &Path) -> PathBuf {
    file.with_extension("last-good.json")
}
