//! The request log: every request the app sends, in one SQLite file (`monitor.sqlite` in the app
//! data folder). This file holds the handle and the write path; reads are in
//! `request_log_query` / `request_log_stats`, retention and samples in `request_log_maintenance`.
//! `RequestLog` is `Send + Sync`: share it in an `Arc`.

use crate::app_paths::app_data_dir;
use crate::agent_call_trail::SentRows;
use crate::request_log_record::{LogRecord, Queued};
use crate::request_log_schema::{open_reader, open_writer};
use crate::request_log_writer::{WriterCounters, WriterMessage, run_writer};
use anyhow::{Context, Result, anyhow};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

const LOG_FILE: &str = "monitor.sqlite";
/// Records waiting for the writer may hold this much; beyond it new ones are dropped.
const QUEUE_BYTE_LIMIT: usize = 64 * 1024 * 1024;

/// `<app data folder>/monitor.sqlite`.
pub fn default_log_path() -> PathBuf {
    app_data_dir().join(LOG_FILE)
}

pub struct RequestLog {
    path: PathBuf,
    /// `None` only while dropping.
    sender: Option<Sender<WriterMessage>>,
    writer: Option<JoinHandle<()>>,
    counters: Arc<WriterCounters>,
}

impl RequestLog {
    /// Creates the file, folder and schema when missing, and starts the writer thread.
    pub fn open(path: &Path) -> Result<RequestLog> {
        let connection = open_writer(path)?;
        let counters = Arc::new(WriterCounters::default());
        let (sender, receiver) = channel();
        let thread_counters = counters.clone();
        let writer = std::thread::Builder::new()
            .name("request-log-writer".into())
            .spawn(move || run_writer(connection, receiver, thread_counters))
            .context("couldn't start the log writer thread")?;
        Ok(RequestLog { path: path.to_path_buf(), sender: Some(sender), writer: Some(writer), counters })
    }

    /// Queues the record and returns at once. It never fails: a record that cannot be queued or
    /// written only raises [`RequestLog::dropped`].
    pub fn append(&self, record: LogRecord) {
        self.append_for(record, None);
    }

    /// `append` for a send whose caller wants to know its row.
    pub(crate) fn append_for(&self, mut record: LogRecord, sent: Option<SentRows>) {
        record.cap_bodies();
        let bytes = record.approximate_bytes();
        if self.counters.queued_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes <= QUEUE_BYTE_LIMIT
            && self.send(WriterMessage::Append(Box::new(Queued { record, sent })))
        {
            return;
        }
        self.counters.queued_bytes.fetch_sub(bytes, Ordering::Relaxed);
        self.counters.dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// Queues another row and returns at once; `false` of `insert` counts as a lost record.
    pub(crate) fn append_job(&self, insert: impl FnOnce(&Connection) -> bool + Send + 'static) {
        let counters = self.counters.clone();
        let job = Box::new(move |connection: &Connection| {
            if !insert(connection) {
                counters.dropped.fetch_add(1, Ordering::Relaxed);
            }
        });
        if !self.send(WriterMessage::Job(job)) {
            self.counters.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Records lost since the store was opened.
    pub fn dropped(&self) -> u64 {
        self.counters.dropped.load(Ordering::Relaxed)
    }

    /// Waits until everything queued before this call has been written or dropped.
    pub fn flush(&self) {
        let (done, wait) = channel();
        if self.send(WriterMessage::Flush(done)) {
            // An error means the writer is gone, so there is nothing left to wait for.
            let _ = wait.recv();
        }
    }

    fn send(&self, message: WriterMessage) -> bool {
        self.sender.as_ref().is_some_and(|sender| sender.send(message).is_ok())
    }

    /// Runs a write on the writer thread, after the queued appends, and waits for its result.
    pub(crate) fn on_writer<T: Send + 'static>(&self, job: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        let (reply, wait) = channel();
        let job = Box::new(move |connection: &Connection| drop(reply.send(job(connection))));
        if !self.send(WriterMessage::Job(job)) {
            return Err(anyhow!("the log writer thread has stopped"));
        }
        wait.recv().context("the log writer thread has stopped")?
    }

    pub(crate) fn reader(&self) -> Result<Connection> {
        open_reader(&self.path)
    }
}

impl Drop for RequestLog {
    /// Writes what is still queued before letting go of the file.
    fn drop(&mut self) {
        self.sender = None;
        if let Some(writer) = self.writer.take() {
            // A panicked writer has nothing left to save.
            let _ = writer.join();
        }
    }
}
