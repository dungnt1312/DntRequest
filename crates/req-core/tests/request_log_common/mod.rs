//! Shared by the request log tests: a real temp folder per test and a record to start from.
#![allow(dead_code)] // each test binary uses its own part of this

use req_core::request_log_record::LogRecord;
use req_core::request_log_store::RequestLog;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let name = format!("req-log-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn db(&self) -> PathBuf {
        self.0.join("monitor.sqlite")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The folder comes second so the store is dropped (file closed) before the folder is removed.
pub fn new_log() -> (RequestLog, TempDir) {
    let dir = TempDir::new();
    (RequestLog::open(&dir.db()).unwrap(), dir)
}

pub fn record(at_ms: u64) -> LogRecord {
    LogRecord {
        at_ms,
        caller: "user".into(),
        method: "GET".into(),
        url: "https://api.test/users".into(),
        host: "api.test".into(),
        status: Some(200),
        outcome: "ok".into(),
        duration_ms: 10,
        ..LogRecord::default()
    }
}
