//! The one thread that writes to the request log. Appends are fire-and-forget: a record the
//! database refuses (locked, disk full, broken schema) is counted as dropped and forgotten.

use crate::project_ref::ProjectKey;
use crate::request_log_record::{LogRecord, Queued};
use crate::request_log_schema::to_db;
use crate::response_value_store::insert_readings;
use rusqlite::{Connection, params};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};

pub(crate) enum WriterMessage {
    Append(Box<Queued>),
    /// Any other write (prune, clear, samples); it replies through its own channel.
    Job(Box<dyn FnOnce(&Connection) + Send>),
    Flush(Sender<()>),
}

#[derive(Default)]
pub(crate) struct WriterCounters {
    pub dropped: AtomicU64,
    pub queued_bytes: AtomicUsize,
}

/// Runs until every sender is gone, after handling what is still queued.
pub(crate) fn run_writer(connection: Connection, messages: Receiver<WriterMessage>, counters: Arc<WriterCounters>) {
    for message in messages {
        match message {
            WriterMessage::Append(queued) => {
                let Queued { record, sent } = *queued;
                match (insert(&connection, &record), sent) {
                    (Ok(row), Some(sent)) => sent.add(row),
                    (Ok(_), None) => {}
                    (Err(_), _) => drop(counters.dropped.fetch_add(1, Ordering::Relaxed)),
                }
                counters.queued_bytes.fetch_sub(record.approximate_bytes(), Ordering::Relaxed);
            }
            WriterMessage::Job(job) => job(&connection),
            // The waiter may have gone away; nothing to do then.
            WriterMessage::Flush(done) => drop(done.send(())),
        }
    }
}

fn json_or_null<T: serde::Serialize>(list: &[T]) -> serde_json::Result<Option<String>> {
    (!list.is_empty()).then(|| serde_json::to_string(list)).transpose()
}

/// The row and its numbers for value panels, or neither. Returns the id of the row.
fn insert(connection: &Connection, record: &LogRecord) -> anyhow::Result<i64> {
    if record.values.is_empty() {
        insert_row(connection, record)?;
        return Ok(connection.last_insert_rowid());
    }
    let transaction = connection.unchecked_transaction()?;
    insert_row(&transaction, record)?;
    let row = transaction.last_insert_rowid();
    insert_readings(&transaction, row, record.at_ms, &record.values)?;
    transaction.commit()?;
    Ok(row)
}

fn insert_row(connection: &Connection, record: &LogRecord) -> anyhow::Result<()> {
    let mut statement = connection.prepare_cached(
        "INSERT INTO request_log (at_ms, caller, caller_detail, collection, item_path, environment, method, url, host,
            status, outcome, error, duration_ms, request_bytes, response_bytes, body_truncated,
            request_headers, response_headers, request_body, response_body, run_id, tests_passed, tests_failed, tests, captures, project, retried, hook_count, hook_error, send_id, parent_send_id, sent_by_hook)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32)",
    )?;
    let passed = record.tests.iter().filter(|t| t.passed).count();
    statement.execute(params![
        to_db(record.at_ms),
        record.caller,
        record.caller_detail,
        record.collection,
        record.item_path,
        record.environment,
        record.method,
        record.url,
        record.host,
        record.status,
        record.outcome,
        record.error,
        to_db(record.duration_ms),
        to_db(record.request_bytes),
        to_db(record.response_bytes),
        record.body_truncated,
        serde_json::to_string(&record.request_headers)?,
        serde_json::to_string(&record.response_headers)?,
        record.request_body,
        record.response_body,
        record.run_id,
        passed as i64,
        (record.tests.len() - passed) as i64,
        json_or_null(&record.tests)?,
        json_or_null(&record.captures)?,
        record.project.as_ref().map(ProjectKey::as_str),
        record.retried,
        record.hook_count,
        record.hook_error,
        record.send_id,
        record.parent_send_id,
        record.sent_by_hook,
    ])?;
    Ok(())
}
