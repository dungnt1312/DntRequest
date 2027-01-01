//! The readings of value panels in the log database. A reading belongs to its log row: they are
//! written together, and a trigger (`request_log_schema`) deletes it with the row, so retention and
//! "Clear log" need no rule of their own.

use crate::captured_values::mask_kept;
use crate::name_match::same_name;
use crate::project_ref::ProjectKey;
use crate::request_log_schema::{from_db, to_db};
use crate::request_log_store::RequestLog;
use crate::response_value_reading::{MetricKey, MetricReading, Reading, judge};
use crate::response_value_rule::{Answer, ValueRule, ValueSource, is_masked};
use crate::secret_guess_guard::RESPONSE_WITHHELD;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

/// Stored answers read for a new panel, newest first.
const BACKFILL_ROWS: u32 = 2000;

/// `value_metric.project` of a metric from before projects were recorded.
const NO_PROJECT: &str = "";

fn source_name(source: ValueSource) -> &'static str {
    match source {
        ValueSource::Body => "body",
        ValueSource::Header => "header",
    }
}

fn columns(reading: Reading) -> (Option<f64>, bool) {
    match reading {
        Reading::Number(number) => (Some(number), false),
        Reading::Missing => (None, false),
        Reading::Hidden => (None, true),
    }
}

/// `(id, backfilled)`.
fn find_metric(connection: &Connection, key: &MetricKey) -> rusqlite::Result<Option<(i64, bool)>> {
    find_metric_of(connection, key.project.as_str(), key)
}

fn find_metric_of(connection: &Connection, project: &str, key: &MetricKey) -> rusqlite::Result<Option<(i64, bool)>> {
    connection
        .prepare_cached("SELECT id, backfilled FROM value_metric WHERE project = ?1 AND request = ?2 AND environment = ?3 AND source = ?4 AND path = ?5")?
        .query_row(params![project, key.request, key.environment, source_name(key.source), key.path], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()
}

/// `(id, backfilled)` of the metric. One from before projects were recorded stays apart: it may be another project's.
fn own_metric(connection: &Connection, key: &MetricKey) -> rusqlite::Result<(i64, bool)> {
    if let Some(found) = find_metric(connection, key)? {
        return Ok(found);
    }
    let id = connection
        .prepare_cached("INSERT INTO value_metric (project, request, environment, source, path) VALUES (?1, ?2, ?3, ?4, ?5)")?
        .insert(params![key.project.as_str(), key.request, key.environment, source_name(key.source), key.path])?;
    Ok((id, false))
}

/// Part of writing the log row `log_id`, in its transaction.
pub(crate) fn insert_readings(connection: &Connection, log_id: i64, at_ms: u64, readings: &[MetricReading]) -> rusqlite::Result<()> {
    for MetricReading { metric, reading } in readings {
        let (y, hidden) = columns(*reading);
        connection
            .prepare_cached("INSERT OR IGNORE INTO value_reading (metric, log_id, at_ms, y, hidden) VALUES (?1, ?2, ?3, ?4, ?5)")?
            .execute(params![own_metric(connection, metric)?.0, log_id, to_db(at_ms), y, hidden])?;
    }
    Ok(())
}

/// Reads the answers of the project the log still holds, once per metric. They are masked already; the secrets of
/// today are looked for once more. Rows without a project are left out: they may be another one's, and agents read these
/// numbers.
pub(crate) fn backfill(ws: &Workspace, log: &RequestLog, request: &str, environment: Option<&str>, rule: &ValueRule) -> Result<()> {
    let key = MetricKey::new(ProjectKey::of(ws), request, environment, rule);
    let reader = log.reader()?;
    let known = find_metric(&reader, &key)?;
    if known.is_some_and(|(_, done)| done) {
        return Ok(());
    }
    let collection = request.split('/').next().unwrap_or_default();
    let mut mask = SecretSet::default();
    TrustedCollection::open(ws, collection)?.add_all_secrets(&mut mask);
    mask_kept(ws, &mut mask);
    let mut found: Vec<(i64, Reading)> = Vec::new();
    {
        let mut statement = reader.prepare(
            "SELECT id, environment, response_headers, response_body, body_truncated FROM request_log
             WHERE collection = ?1 AND item_path = ?2 AND status IS NOT NULL AND project = ?5
               AND id NOT IN (SELECT log_id FROM value_reading WHERE metric = ?3) ORDER BY id DESC LIMIT ?4",
        )?;
        let mut rows = statement.query(params![collection, request, known.map_or(-1, |(id, _)| id), BACKFILL_ROWS, key.project.as_str()])?;
        while let Some(row) = rows.next()? {
            let sent: Option<String> = row.get(1)?;
            if environment.is_some_and(|wanted| !sent.is_some_and(|sent| same_name(wanted, &sent))) {
                continue;
            }
            let (headers, body): (String, Option<String>) = (row.get(2)?, row.get(3)?);
            // Without the whole body nobody knows what the value was: no reading at all.
            if rule.source == ValueSource::Body && (body.is_none() || row.get(4)?) {
                continue;
            }
            found.push((row.get(0)?, read_stored(rule, &headers, body.as_deref(), &mask)));
        }
    }
    log.on_writer(move |connection| {
        let transaction = connection.unchecked_transaction()?;
        let (metric, _) = own_metric(&transaction, &key)?;
        for (log_id, reading) in found {
            let (y, hidden) = columns(reading);
            // From the log row, which may be gone by now.
            transaction
                .prepare_cached("INSERT OR IGNORE INTO value_reading (metric, log_id, at_ms, y, hidden) SELECT ?1, id, at_ms, ?3, ?4 FROM request_log WHERE id = ?2")?
                .execute(params![metric, log_id, y, hidden])?;
        }
        transaction.execute("UPDATE value_metric SET backfilled = 1 WHERE id = ?1", [metric])?;
        transaction.commit().context("couldn't collect the values of stored responses")
    })
}

/// The newest answer of a request the log can show, as it was masked.
pub struct StoredAnswer {
    pub at_ms: u64,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// `None` when no whole body is kept. For the user: without one of the project, one from before projects were recorded.
pub fn latest_stored_answer(log: &RequestLog, project: &ProjectKey, request: &str, environment: Option<&str>) -> Result<Option<StoredAnswer>> {
    let collection = request.split('/').next().unwrap_or_default();
    let found = log
        .reader()?
        .prepare(
            "SELECT at_ms, response_headers, response_body FROM request_log
             WHERE collection = ?1 AND item_path = ?2 AND (?3 IS NULL OR environment = ?3 COLLATE NOCASE)
               AND (project = ?4 OR project IS NULL)
               AND response_body IS NOT NULL AND NOT body_truncated ORDER BY project IS NULL, id DESC LIMIT 1",
        )?
        .query_row(params![collection, request, environment, project.as_str()], |row| {
            let headers: String = row.get(1)?;
            Ok(StoredAnswer { at_ms: from_db(row.get(0)?), headers: serde_json::from_str(&headers).unwrap_or_default(), body: row.get(2)? })
        })
        .optional();
    found.context("couldn't read the stored response")
}

fn read_stored(rule: &ValueRule, headers: &str, body: Option<&str>, mask: &SecretSet) -> Reading {
    if body == Some(RESPONSE_WITHHELD) {
        return Reading::Hidden;
    }
    let headers: Vec<(String, String)> = serde_json::from_str(headers).unwrap_or_default();
    let json = body.filter(|_| rule.source == ValueSource::Body).and_then(|body| serde_json::from_str(body).ok());
    match rule.pick(&Answer { json: json.as_ref(), headers: &headers }) {
        Err(_) => Reading::Missing,
        Ok(text) if is_masked(&text) => Reading::Hidden,
        Ok(text) => judge(&text, if rule.source == ValueSource::Body { body.unwrap_or_default() } else { &text }, mask),
    }
}

/// The readings within `[from_ms, to_ms]` in the order they were logged, and when the first one kept
/// was logged. `with_unassigned`, for the user only, adds those from before projects were recorded.
pub(crate) fn readings(log: &RequestLog, key: &MetricKey, with_unassigned: bool, from_ms: u64, to_ms: u64) -> Result<(Vec<(u64, Reading)>, Option<u64>)> {
    let reader = log.reader()?;
    let own = find_metric(&reader, key)?;
    let unassigned = if with_unassigned { find_metric_of(&reader, NO_PROJECT, key)? } else { None };
    // No metric has the id -1.
    let [own, unassigned] = [own, unassigned].map(|found| found.map_or(-1, |(id, _)| id));
    let since: Option<i64> = reader.query_row("SELECT MIN(at_ms) FROM value_reading WHERE metric IN (?1, ?2)", [own, unassigned], |row| row.get(0))?;
    let mut statement = reader.prepare("SELECT at_ms, y, hidden FROM value_reading WHERE metric IN (?1, ?2) AND at_ms BETWEEN ?3 AND ?4 ORDER BY at_ms, log_id")?;
    let rows = statement.query_map(params![own, unassigned, to_db(from_ms), to_db(to_ms)], |row| {
        let reading = match (row.get::<_, Option<f64>>(1)?, row.get(2)?) {
            (Some(number), _) => Reading::Number(number),
            (None, true) => Reading::Hidden,
            (None, false) => Reading::Missing,
        };
        Ok((from_db(row.get(0)?), reading))
    })?;
    Ok((rows.collect::<rusqlite::Result<_>>().context("couldn't read the collected values")?, since.map(from_db)))
}
