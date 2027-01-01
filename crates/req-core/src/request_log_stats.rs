//! Numbers for the Monitor view: KPI tiles, requests per time bucket and top failing requests.
//! A request counts as sent unless the outcome is `blocked`, `denied` or `cancelled` (the user stopped it, which
//! says nothing about the server); a failure is `http_error` or `network_error`, a time-out included.

use crate::request_log_filter::LogFilter;
use crate::request_log_schema::{from_db, to_db};
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most buckets a chart may ask for.
pub(crate) const BUCKET_LIMIT: u64 = 10_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kpis {
    /// Every matching row, blocked and denied included.
    pub requests: u64,
    pub errors: u64,
    /// `errors` / sent requests, 0.0 to 1.0.
    pub error_rate: f64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub p99_ms: u64,
    /// Rounded to whole milliseconds.
    pub avg_ms: u64,
    pub blocked: u64,
    pub denied: u64,
    /// Stopped by the user: no error, and their time says nothing about the server.
    pub cancelled: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bucket {
    /// Start of the bucket, a multiple of the bucket size.
    pub at_ms: u64,
    pub user: u32,
    pub chat: u32,
    pub mcp: u32,
    pub schedule: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FailingRequest {
    pub method: String,
    /// The item path, or for an unsaved request the URL without its query.
    pub url_or_path: String,
    pub failures: u64,
    /// Times it was sent within the filter.
    pub total: u64,
}

/// Nearest-rank percentile of an ascending list; 0 when it is empty.
pub(crate) fn percentile(sorted: &[u64], percent: usize) -> u64 {
    let rank = (sorted.len() * percent).div_ceil(100);
    sorted.get(rank.saturating_sub(1)).copied().unwrap_or(0)
}

pub(crate) fn average(durations: &[u64]) -> u64 {
    let sum: u128 = durations.iter().map(|d| u128::from(*d)).sum();
    let count = durations.len().max(1) as u128;
    u64::try_from((sum + count / 2) / count).unwrap_or(u64::MAX)
}

pub(crate) const SENT_SQL: &str = "outcome NOT IN ('blocked', 'denied', 'cancelled')";
pub(crate) const FAILED_SQL: &str = "outcome IN ('http_error', 'network_error')";

fn sent_durations(connection: &Connection, filter: &LogFilter) -> rusqlite::Result<Vec<u64>> {
    let (clause, values) = filter.where_clause();
    let sql = format!("SELECT duration_ms FROM request_log{clause} AND {SENT_SQL} ORDER BY duration_ms");
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values), |row| row.get(0).map(from_db))?;
    rows.collect()
}

pub fn kpis(log: &RequestLog, filter: &LogFilter) -> Result<Kpis> {
    let connection = log.reader()?;
    // One transaction, so the counts and percentiles see the same rows.
    let snapshot = connection.unchecked_transaction()?;
    let (clause, values) = filter.where_clause();
    let sql = format!(
        "SELECT COUNT(*), TOTAL({FAILED_SQL}), TOTAL(outcome = 'blocked'), \
         TOTAL(outcome = 'denied'), TOTAL(outcome = 'cancelled') FROM request_log{clause}"
    );
    // TOTAL() is a float and, unlike SUM(), 0 for no rows.
    let (requests, errors, blocked, denied, cancelled) = snapshot.query_row(&sql, params_from_iter(values), |row| {
        let total = |at: usize| row.get::<_, f64>(at).map(|n| n as u64);
        Ok((from_db(row.get(0)?), total(1)?, total(2)?, total(3)?, total(4)?))
    })?;
    let durations = sent_durations(&snapshot, filter).context("couldn't compute statistics")?;
    let error_rate = if durations.is_empty() { 0.0 } else { errors as f64 / durations.len() as f64 };
    Ok(Kpis {
        requests,
        errors,
        error_rate,
        p50_ms: percentile(&durations, 50),
        p95_ms: percentile(&durations, 95),
        p99_ms: percentile(&durations, 99),
        avg_ms: average(&durations),
        blocked,
        denied,
        cancelled,
    })
}

/// Requests per caller per bucket, oldest first. With both `from_ms` and `to_ms` set, buckets
/// without requests are included; otherwise only those that have some.
pub fn buckets(log: &RequestLog, filter: &LogFilter, bucket_ms: u64) -> Result<Vec<Bucket>> {
    ensure!(bucket_ms > 0, "the bucket width must be greater than 0");
    let empty = |index: u64| Bucket { at_ms: index.saturating_mul(bucket_ms), ..Bucket::default() };
    let mut found = BTreeMap::new();
    if let (Some(from), Some(to)) = (filter.from_ms, filter.to_ms) {
        if from > to {
            return Ok(Vec::new());
        }
        let (first, last) = (from / bucket_ms, to / bucket_ms);
        ensure!(last - first < BUCKET_LIMIT, "the range has too many buckets");
        found.extend((first..=last).map(|index| (index, empty(index))));
    }
    let connection = log.reader()?;
    let (clause, mut values) = filter.where_clause();
    values.insert(0, Value::Integer(to_db(bucket_ms)));
    let sql = format!("SELECT at_ms / ? AS slot, caller, COUNT(*) FROM request_log{clause} GROUP BY slot, caller");
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    while let Some(row) = rows.next()? {
        let index = from_db(row.get(0)?);
        let count: u32 = row.get(2)?;
        let bucket = found.entry(index).or_insert_with(|| empty(index));
        match row.get::<_, String>(1)?.as_str() {
            "user" => bucket.user = count,
            "chat" => bucket.chat = count,
            "mcp" => bucket.mcp = count,
            "schedule" => bucket.schedule = count,
            _ => {}
        }
    }
    Ok(found.into_values().collect())
}

/// The `n` requests with the most failures; on a tie the one sent less often (higher rate) first.
pub fn top_failing(log: &RequestLog, filter: &LogFilter, n: u32) -> Result<Vec<FailingRequest>> {
    let connection = log.reader()?;
    let (clause, mut values) = filter.where_clause();
    values.push(Value::Integer(n.into()));
    let sql = format!(
        "SELECT {} AS verb, {} AS name, \
         SUM({FAILED_SQL}) AS failures, COUNT(*) AS total \
         FROM request_log{clause} AND {SENT_SQL} \
         GROUP BY verb, name HAVING failures > 0 ORDER BY failures DESC, total, name, verb LIMIT ?",
        filter.method_sql(),
        filter.name_sql()
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values), |row| {
        Ok(FailingRequest { method: row.get(0)?, url_or_path: row.get(1)?, failures: from_db(row.get(2)?), total: from_db(row.get(3)?) })
    })?;
    rows.collect::<rusqlite::Result<_>>().context("couldn't compute the top failing requests")
}
