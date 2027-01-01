//! Self-update: where updates come from, when to ask and what is remembered between starts, in
//! `%APPDATA%\ReqStudio\update-state.json`: the source, the auto-check switch, the last check, a dismissed version
//! and the ETag of an "up to date" answer (sent as `If-None-Match`; a 304 costs no API quota). All profiles share the
//! file, because they share the exe; every change reads it again under a named mutex.

use crate::app_paths::write_file_atomic;
use crate::app_update_source::parse_source;
use crate::data_root::DataRoot;
use crate::named_mutex::ProcessTurn;
use crate::profile_instance::path_mark;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where a release build looks for updates until the user names another repository or clears the field.
pub const DEFAULT_UPDATE_SOURCE: &str = "dungnt1312/DntRequest";

/// Automatic checks: at most one per 6 hours (the button in Settings always checks).
pub const CHECK_EVERY_MS: u64 = 6 * 60 * 60 * 1000;
/// After a failed automatic check (offline, rate limit) the next one is due in 15 minutes.
pub const RETRY_AFTER_ERROR_MS: u64 = 15 * 60 * 1000;
/// Minimum gap between two manual "Check now" checks.
pub const MANUAL_CHECK_MIN_GAP_MS: u64 = 60 * 1000;

/// Leave to ask GitHub once. Only `UpdateState::check_request` makes one and the updater sends nothing without it, so
/// a cleared source or a switched off check cannot lead to a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRequest {
    source: String,
    etag: Option<String>,
}

impl CheckRequest {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    /// `owner/repo` on GitHub. Empty: updates are off, nobody is asked.
    pub source: String,
    /// Settings > "Check for updates automatically".
    pub auto_check: bool,
    pub last_check_ms: u64,
    /// Version the owner hid the banner for; not announced again.
    pub dismissed_version: Option<String>,
    /// ETag of the release list from the last "up to date" answer, and the app version it was
    /// stored for (a different running version must not trust it).
    pub etag: Option<String>,
    pub etag_app_version: Option<String>,
    /// Start of the last "Check now" (rate-limit friendliness).
    pub last_manual_check_ms: u64,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self { source: String::new(), auto_check: true, last_check_ms: 0, dismissed_version: None, etag: None, etag_app_version: None, last_manual_check_ms: 0 }
    }
}

impl UpdateState {
    /// What is remembered about the releases of another repository does not count for this one.
    pub fn set_source(&mut self, source: String) {
        if self.source != source {
            *self = Self { source, auto_check: self.auto_check, last_manual_check_ms: self.last_manual_check_ms, ..Self::default() };
        }
    }

    /// The stored ETag if it was recorded by this app version.
    pub fn etag_for(&self, current: &str) -> Option<&str> {
        (self.etag_app_version.as_deref() == Some(current)).then_some(self.etag.as_deref()).flatten()
    }

    pub fn remember_etag(&mut self, current: &str, etag: Option<String>) {
        self.etag_app_version = etag.is_some().then(|| current.to_owned());
        self.etag = etag;
    }

    /// Milliseconds left before a manual check is allowed again (0 = allowed now).
    pub fn manual_check_wait_ms(&self, now_ms: u64) -> u64 {
        if self.last_manual_check_ms == 0 {
            return 0;
        }
        MANUAL_CHECK_MIN_GAP_MS.saturating_sub(now_ms.saturating_sub(self.last_manual_check_ms))
    }

    /// An automatic check should run now (never checked yet, or the last one is 6 h old).
    pub fn auto_check_due(&self, now_ms: u64) -> bool {
        self.has_source() && self.auto_check && (self.last_check_ms == 0 || now_ms.saturating_sub(self.last_check_ms) >= CHECK_EVERY_MS)
    }

    /// A usable source is set. Without one nobody is ever asked, by no way.
    pub fn has_source(&self) -> bool {
        self.valid_source().is_some()
    }

    fn valid_source(&self) -> Option<String> {
        parse_source(&self.source).ok().filter(|source| !source.is_empty())
    }

    /// The question to GitHub, if these settings allow one now. `manual`: the user pressed "Check now", which works with
    /// the automatic check switched off, but not without a source.
    pub fn check_request(&self, manual: bool, now_ms: u64, current: &str) -> Option<CheckRequest> {
        let source = self.valid_source()?;
        let wanted = if manual { self.manual_check_wait_ms(now_ms) == 0 } else { self.auto_check_due(now_ms) };
        wanted.then(|| CheckRequest { source, etag: self.etag_for(current).map(str::to_owned) })
    }

    /// Records a finished check: success waits the full 6 h, failure only `RETRY_AFTER_ERROR_MS`.
    pub fn mark_checked(&mut self, now_ms: u64, ok: bool) {
        let stamp = if ok { now_ms } else { now_ms.saturating_sub(CHECK_EVERY_MS - RETRY_AFTER_ERROR_MS) };
        self.last_check_ms = stamp.max(1); // 0 means "never checked"
    }

    pub fn is_dismissed(&self, version: &str) -> bool {
        self.dismissed_version.as_deref() == Some(version)
    }

    pub fn load() -> UpdateState {
        Self::load_from(&state_file())
    }

    fn load_from(file: &Path) -> UpdateState {
        // A debug build cannot install a release, so it has no source of its own.
        Self::from_file(std::fs::read(file), if cfg!(debug_assertions) { "" } else { DEFAULT_UPDATE_SOURCE })
    }

    /// `default_source` counts only where no source was ever stored: no file yet, or one without the field. A stored
    /// empty one is the user's "off". A file that cannot be read may have said "off", so it means off too.
    pub fn from_file(file: std::io::Result<Vec<u8>>, default_source: &str) -> UpdateState {
        let bytes = match file {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self { source: default_source.into(), ..Self::default() },
            Err(_) => return Self::default(),
        };
        let Ok(fields) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes) else { return Self::default() };
        let source_stored = fields.contains_key("source");
        match serde_json::from_value::<Self>(fields.into()) {
            Ok(state) if source_stored => state,
            Ok(state) => Self { source: default_source.into(), ..state },
            Err(_) => Self::default(),
        }
    }

    /// Best effort: a failed write only means an extra check next start. Returns the changed state.
    pub fn change(edit: impl FnOnce(&mut Self)) -> UpdateState {
        Self::change_at(&state_file(), edit)
    }

    pub fn change_at(file: &Path, edit: impl FnOnce(&mut Self)) -> UpdateState {
        let _turn = ProcessTurn::wait(&format!("Local\\ReqStudio.UpdateState.{}", path_mark(file)), Duration::from_secs(2)).ok();
        let mut state = Self::load_from(file);
        edit(&mut state);
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&state) {
            let _ = write_file_atomic(file, &bytes);
        }
        state
    }
}

fn state_file() -> PathBuf {
    DataRoot::current().shared_dir().join("update-state.json")
}
