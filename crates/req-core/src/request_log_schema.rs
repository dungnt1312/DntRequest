//! SQLite side of the request log: opening the writer and reader connections, the schema and
//! the small integer conversions. Body columns come last so list and statistics scans do not
//! have to walk past them.

use crate::agent_activity_log::ACTIVITY_SCHEMA;
use crate::request_log_project_migration::add_projects;
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

/// How long a write waits for a lock before the record is dropped.
const WRITER_BUSY_TIMEOUT: Duration = Duration::from_millis(500);
const READER_BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// While opening: another process may be bringing a large log up to date.
const OPENING_BUSY_TIMEOUT: Duration = Duration::from_secs(15);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS request_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms INTEGER NOT NULL,
    caller TEXT NOT NULL,
    caller_detail TEXT,
    collection TEXT,
    item_path TEXT,
    environment TEXT,
    method TEXT NOT NULL,
    url TEXT NOT NULL,
    host TEXT NOT NULL,
    status INTEGER,
    outcome TEXT NOT NULL,
    error TEXT,
    duration_ms INTEGER NOT NULL,
    request_bytes INTEGER NOT NULL,
    response_bytes INTEGER NOT NULL,
    body_truncated INTEGER NOT NULL,
    request_headers TEXT NOT NULL,
    response_headers TEXT NOT NULL,
    request_body TEXT,
    response_body TEXT
);
CREATE INDEX IF NOT EXISTS request_log_at ON request_log (at_ms);
CREATE INDEX IF NOT EXISTS request_log_item ON request_log (collection, item_path);
CREATE INDEX IF NOT EXISTS request_log_caller ON request_log (caller);
-- Points of panels. An empty project (here and below): from before projects were recorded.
CREATE TABLE IF NOT EXISTS metric_sample (panel TEXT NOT NULL, at_ms INTEGER NOT NULL, x TEXT NOT NULL, y REAL NOT NULL, project TEXT NOT NULL DEFAULT '');
-- Numbers of value panels, one per metric and log row; y is NULL when there was none or it is hidden.
CREATE TABLE IF NOT EXISTS value_metric (
    id INTEGER PRIMARY KEY,
    request TEXT NOT NULL,
    environment TEXT NOT NULL,
    source TEXT NOT NULL,
    path TEXT NOT NULL,
    backfilled INTEGER NOT NULL DEFAULT 0,
    project TEXT NOT NULL DEFAULT '',
    UNIQUE (project, request, environment, source, path)
);
CREATE TABLE IF NOT EXISTS value_reading (
    metric INTEGER NOT NULL,
    log_id INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    y REAL,
    hidden INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (log_id, metric)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS value_reading_metric ON value_reading (metric, at_ms, log_id, y, hidden);
CREATE TRIGGER IF NOT EXISTS value_reading_follows_log AFTER DELETE ON request_log
BEGIN DELETE FROM value_reading WHERE log_id = OLD.id; END;
";

/// Added after the first release, so an older file gets them one by one. A row without a `project` is from before
/// projects were recorded.
const ADDED_COLUMNS: [(&str, &str); 12] =
    [("hook_count", "INTEGER NOT NULL DEFAULT 0"), ("hook_error", "TEXT"), ("retried", "TEXT"), ("project", "TEXT"), ("run_id", "TEXT"), ("tests_passed", "INTEGER NOT NULL DEFAULT 0"), ("tests_failed", "INTEGER NOT NULL DEFAULT 0"), ("tests", "TEXT"), ("captures", "TEXT"), ("send_id", "TEXT"), ("parent_send_id", "TEXT"), ("sent_by_hook", "TEXT")];

fn add_columns(connection: &Connection) -> rusqlite::Result<()> {
    for (name, kind) in ADDED_COLUMNS {
        let known: bool = connection.query_row("SELECT COUNT(*) FROM pragma_table_info('request_log') WHERE name = ?1", [name], |row| row.get(0))?;
        if !known && let Err(error) = connection.execute_batch(&format!("ALTER TABLE request_log ADD COLUMN {name} {kind}")) {
            // Another process (the command line runner) may have added it at the same moment.
            if !error.to_string().contains("duplicate column") {
                return Err(error);
            }
        }
    }
    connection.execute_batch("CREATE INDEX IF NOT EXISTS request_log_run ON request_log (run_id, at_ms) WHERE run_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS request_log_parent ON request_log (parent_send_id) WHERE parent_send_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS request_log_hooked ON request_log (id) WHERE hook_count > 0;
        CREATE INDEX IF NOT EXISTS request_log_send ON request_log (send_id) WHERE send_id IS NOT NULL;")
}

pub(crate) fn open_writer(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).context("couldn't create the log folder")?;
    }
    let connection = Connection::open(path).context("couldn't open the request log")?;
    connection.busy_timeout(OPENING_BUSY_TIMEOUT)?;
    // auto_vacuum only takes effect on an empty database, so it comes before WAL and the tables.
    connection
        .execute_batch("PRAGMA auto_vacuum = INCREMENTAL; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
        .and_then(|()| connection.execute_batch(SCHEMA))
        .and_then(|()| connection.execute_batch(ACTIVITY_SCHEMA))
        .and_then(|()| add_columns(&connection))
        .and_then(|()| add_projects(&connection))
        .context("couldn't initialise the request log")?;
    connection.busy_timeout(WRITER_BUSY_TIMEOUT)?;
    Ok(connection)
}

/// A fresh read-only connection: readers never share state with the writer thread.
pub(crate) fn open_reader(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags).context("couldn't read the request log")?;
    connection.busy_timeout(READER_BUSY_TIMEOUT)?;
    Ok(connection)
}

/// SQLite integers are signed; values past `i64::MAX` are clamped.
pub(crate) fn to_db(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn from_db(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}
