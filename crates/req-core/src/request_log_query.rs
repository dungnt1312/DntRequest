//! Reading the log: the table rows (no headers or bodies), their count and one row in full.
//! Each call uses its own read connection, so it can run on a background thread while writing.

use crate::project_ref::ProjectKey;
use crate::request_assertions::AssertionResult;
use crate::request_captures::CaptureResult;
use crate::request_log_filter::LogFilter;
use crate::request_log_schema::{from_db, to_db};
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, Row, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};

fn is_zero(count: &u32) -> bool {
    *count == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LogRow {
    pub id: i64,
    pub at_ms: u64,
    pub caller: String,
    pub caller_detail: Option<String>,
    pub collection: Option<String>,
    pub item_path: Option<String>,
    pub environment: Option<String>,
    pub method: String,
    pub url: String,
    pub host: String,
    pub status: Option<u16>,
    pub outcome: String,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub request_bytes: u64,
    pub response_bytes: u64,
    pub body_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default)]
    pub tests_passed: u32,
    #[serde(default)]
    pub tests_failed: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hook_count: u32,
    /// `Hook failed: collection after: Line 3: ...`, masked; the outcome says whether an answer came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_error: Option<String>,
    /// See `LogRecord`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_send_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_by_hook: Option<String>,
    /// `None` = from before projects were recorded. A path: not part of what tools return.
    #[serde(skip)]
    pub project: Option<ProjectKey>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LogDetail {
    pub row: LogRow,
    pub request_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub response_headers: Vec<(String, String)>,
    pub response_body: Option<String>,
    #[serde(default)]
    pub tests: Vec<AssertionResult>,
    #[serde(default)]
    pub captures: Vec<CaptureResult>,
    /// `retried after refreshing token`: the answer is that of the second request. `sent once, ...`: there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retried: Option<String>,
}

const ROW_COLUMNS: &str = "id, at_ms, caller, caller_detail, collection, item_path, environment, method, url, host, \
    status, outcome, error, duration_ms, request_bytes, response_bytes, body_truncated, run_id, tests_passed, tests_failed, project, hook_count, hook_error, send_id, parent_send_id, sent_by_hook";

/// Newest first, with the values of `clause`, a limit and an offset. The rows are chosen from the statistics index
/// alone: the filter would otherwise have to walk past the bodies of every row to its project.
pub(crate) fn rows_sql(clause: &str) -> String {
    format!(
        "SELECT {ROW_COLUMNS} FROM request_log WHERE id IN \
         (SELECT id FROM request_log{clause} ORDER BY at_ms DESC, id DESC LIMIT ? OFFSET ?) ORDER BY at_ms DESC, id DESC"
    )
}

/// Reads the columns of [`ROW_COLUMNS`], in that order.
fn read_row(row: &Row) -> rusqlite::Result<LogRow> {
    Ok(LogRow {
        id: row.get(0)?,
        at_ms: from_db(row.get(1)?),
        caller: row.get(2)?,
        caller_detail: row.get(3)?,
        collection: row.get(4)?,
        item_path: row.get(5)?,
        environment: row.get(6)?,
        method: row.get(7)?,
        url: row.get(8)?,
        host: row.get(9)?,
        status: row.get(10)?,
        outcome: row.get(11)?,
        error: row.get(12)?,
        duration_ms: from_db(row.get(13)?),
        request_bytes: from_db(row.get(14)?),
        response_bytes: from_db(row.get(15)?),
        body_truncated: row.get(16)?,
        run_id: row.get(17)?,
        tests_passed: row.get(18)?,
        tests_failed: row.get(19)?,
        project: row.get::<_, Option<String>>(20)?.map(ProjectKey::stored),
        hook_count: row.get(21)?,
        hook_error: row.get(22)?,
        send_id: row.get(23)?,
        parent_send_id: row.get(24)?,
        sent_by_hook: row.get(25)?,
    })
}

/// Headers or results that do not parse show as none rather than hiding the whole row.
fn read_list<T: serde::de::DeserializeOwned>(row: &Row, index: usize) -> rusqlite::Result<Vec<T>> {
    Ok(serde_json::from_str(&row.get::<_, Option<String>>(index)?.unwrap_or_default()).unwrap_or_default())
}

impl RequestLog {
    /// Newest first; rows of the same millisecond come latest-written first.
    pub fn query(&self, filter: &LogFilter, limit: u32, offset: u32) -> Result<Vec<LogRow>> {
        let connection = self.reader()?;
        let (clause, mut values) = filter.where_clause();
        values.push(Value::Integer(to_db(limit.into())));
        values.push(Value::Integer(to_db(offset.into())));
        let mut statement = connection.prepare(&rows_sql(&clause))?;
        let rows = statement.query_map(params_from_iter(values), read_row)?;
        rows.collect::<rusqlite::Result<_>>().context("couldn't read the request log")
    }

    pub fn count(&self, filter: &LogFilter) -> Result<u64> {
        let (clause, values) = filter.where_clause();
        let sql = format!("SELECT COUNT(*) FROM request_log{clause}");
        let count = self.reader()?.query_row(&sql, params_from_iter(values), |row| row.get(0))?;
        Ok(from_db(count))
    }

    /// The requests the hooks of the send `send_id` sent, in order.
    pub fn sent_by_hooks(&self, send_id: &str) -> Result<Vec<LogRow>> {
        self.joined("parent_send_id", send_id)
    }

    /// The send whose hook sent a request with this `parent_send_id`.
    pub fn parent_send(&self, parent_send_id: &str) -> Result<Option<LogRow>> {
        Ok(self.joined("send_id", parent_send_id)?.pop())
    }

    fn joined(&self, column: &'static str, id: &str) -> Result<Vec<LogRow>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare(&format!("SELECT {ROW_COLUMNS} FROM request_log WHERE {column} = ?1 ORDER BY id LIMIT 100"))?;
        let rows = statement.query_map([id], read_row)?;
        rows.collect::<rusqlite::Result<_>>().context("couldn't read the request log")
    }

    /// `None` when the row does not exist (for example pruned meanwhile).
    pub fn detail(&self, id: i64) -> Result<Option<LogDetail>> {
        let sql = format!(
            "SELECT {ROW_COLUMNS}, request_headers, request_body, response_headers, response_body, tests, captures, retried FROM request_log WHERE id = ?1"
        );
        let found = self.reader()?.query_row(&sql, [id], |row| {
            Ok(LogDetail {
                row: read_row(row)?,
                request_headers: read_list(row, 26)?,
                request_body: row.get(27)?,
                response_headers: read_list(row, 28)?,
                response_body: row.get(29)?,
                tests: read_list(row, 30)?,
                captures: read_list(row, 31)?,
                retried: row.get(32)?,
            })
        });
        found.optional().context("couldn't read the log entry")
    }
}
