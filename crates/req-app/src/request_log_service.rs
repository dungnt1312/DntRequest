//! The app-wide request log as a GPUI global: `monitor.sqlite` opened once on a background thread,
//! flushed on quit, and pruned at start-up and hourly with the retention settings. A log that
//! cannot be opened never stops the app: sends go on unlogged and Monitor shows the reason.

use crate::ui_prefs::UiPrefs;
use gpui_kit::*;
use req_core::app_paths::app_data_dir;
use req_core::error_log::note_error;
use req_core::request_history_import::import_history;
use req_core::request_log_store::{RequestLog, default_log_path};
use req_core::workspace_store::Workspace;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);
const DAY_MS: u64 = 86_400_000;

/// Cheap to clone and `Send`, so server and background threads can carry it.
#[derive(Clone, Default)]
pub struct LogHandle(Arc<OnceLock<Result<Arc<RequestLog>, String>>>);

impl LogHandle {
    /// The open log, or why there is none. The first call opens the file (others wait for it).
    pub fn open(&self) -> Result<Arc<RequestLog>, String> {
        self.0
            .get_or_init(|| {
                let opened = RequestLog::open(&default_log_path()).map(Arc::new);
                opened.inspect_err(|err| note_error("couldn't open the request log", err.as_ref())).map_err(|err| format!("{err:#}"))
            })
            .clone()
    }

    pub fn log(&self) -> Option<Arc<RequestLog>> {
        self.open().ok()
    }

    /// Waits for queued records; does nothing when the log was never opened.
    pub fn flush(&self) {
        if let Some(Ok(log)) = self.0.get() {
            log.flush();
        }
    }

    /// Moves the v0.1 `history.jsonl` into the log, once.
    fn import_old_history(&self) {
        let Some(log) = self.log() else { return };
        let workspace = Workspace::open(UiPrefs::load().workspace_dir()).ok();
        if let Err(err) = import_history(&app_data_dir(), workspace.as_ref(), &log) {
            note_error("couldn't move the old history into the request log", err.as_ref());
        }
    }

    /// Deletes what the retention settings no longer keep. Blocks: background threads only.
    pub fn prune(&self) {
        let Some(log) = self.log() else { return };
        let prefs = UiPrefs::load();
        let max_age = u64::from(prefs.retention_days()) * DAY_MS;
        if let Err(err) = log.prune(max_age, u64::from(prefs.max_log_mb()) * 1024 * 1024) {
            note_error("couldn't remove old rows of the request log", err.as_ref());
        }
    }
}

struct RequestLogService(LogHandle);

impl Global for RequestLogService {}

/// Installs the global; call before anything that sends requests.
pub fn init(cx: &mut App) {
    let handle = LogHandle::default();
    let pruner = handle.clone();
    let spawned = std::thread::Builder::new().name("request-log-retention".into()).spawn(move || {
        pruner.import_old_history();
        loop {
            pruner.prune();
            std::thread::sleep(PRUNE_EVERY);
        }
    });
    if let Err(err) = spawned {
        note_error("couldn't start the log retention thread", &err);
    }
    let on_quit = handle.clone();
    // Flushed before the future is returned: GPUI gives quit futures only a moment.
    cx.on_app_quit(move |_| {
        on_quit.flush();
        async {}
    })
    .detach();
    cx.set_global(RequestLogService(handle));
}

/// Tests of views: nothing is logged and no file is opened.
#[cfg(test)]
pub fn init_without_log(cx: &mut App) {
    let handle = LogHandle::default();
    let _ = handle.0.set(Err("no log in tests".into()));
    cx.set_global(RequestLogService(handle));
}

pub fn handle(cx: &App) -> LogHandle {
    cx.global::<RequestLogService>().0.clone()
}
