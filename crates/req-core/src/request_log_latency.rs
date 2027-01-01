//! Latency percentiles of the request log: per time bucket for the chart and per request for the
//! table. Percentiles are nearest-rank over what was sent and not stopped by the user (`SENT_SQL`). The
//! queries read the statistics index only, then sort in memory: 100 000 rows take a moment.

use crate::request_log_filter::LogFilter;
use crate::request_log_schema::{from_db, to_db};
use crate::request_log_stats::{BUCKET_LIMIT, FAILED_SQL, SENT_SQL, average, percentile};
use crate::request_log_store::RequestLog;
use anyhow::{Context, Result, ensure};
use rusqlite::{params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LatencyBucket {
    /// Start of the bucket, a multiple of the bucket size.
    pub at_ms: u64,
    /// Requests sent; without any the times are 0 and mean nothing.
    pub count: u64,
    pub avg_ms: u64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub p99_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestLatency {
    pub method: String,
    /// The item path, or for an unsaved request the URL without its query.
    pub url_or_path: String,
    pub count: u64,
    pub errors: u64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub p99_ms: u64,
}

impl RequestLatency {
    /// 0.0 to 1.0.
    pub fn error_rate(&self) -> f64 {
        self.errors as f64 / self.count.max(1) as f64
    }
}

/// Oldest first. With both `from_ms` and `to_ms` set, buckets without requests are included.
pub fn latency_buckets(log: &RequestLog, filter: &LogFilter, bucket_ms: u64) -> Result<Vec<LatencyBucket>> {
    ensure!(bucket_ms > 0, "the bucket width must be greater than 0");
    let mut found: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    if let (Some(from), Some(to)) = (filter.from_ms, filter.to_ms) {
        if from > to {
            return Ok(Vec::new());
        }
        let (first, last) = (from / bucket_ms, to / bucket_ms);
        ensure!(last - first < BUCKET_LIMIT, "the range has too many buckets");
        found.extend((first..=last).map(|index| (index, Vec::new())));
    }
    let connection = log.reader()?;
    let (clause, mut values) = filter.where_clause();
    values.insert(0, Value::Integer(to_db(bucket_ms)));
    let sql = format!("SELECT at_ms / ?, duration_ms FROM request_log{clause} AND {SENT_SQL}");
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    while let Some(row) = rows.next()? {
        found.entry(from_db(row.get(0)?)).or_default().push(from_db(row.get(1)?));
    }
    let bucket = |(index, mut durations): (u64, Vec<u64>)| {
        durations.sort_unstable();
        let rank = |percent| percentile(&durations, percent);
        LatencyBucket { at_ms: index.saturating_mul(bucket_ms), count: durations.len() as u64, avg_ms: average(&durations), p50_ms: rank(50), p95_ms: rank(95), p99_ms: rank(99) }
    };
    Ok(found.into_iter().map(bucket).collect())
}

/// The `n` slowest requests by p95; on a tie the one sent more often first.
pub fn request_latency(log: &RequestLog, filter: &LogFilter, n: u32) -> Result<Vec<RequestLatency>> {
    let connection = log.reader()?;
    let (clause, values) = filter.where_clause();
    let sql = format!("SELECT {}, {}, {FAILED_SQL}, duration_ms FROM request_log{clause} AND {SENT_SQL}", filter.method_sql(), filter.name_sql());
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params_from_iter(values)).context("couldn't compute the latency per request")?;
    // Method, then name: looked up by reference, so that a row costs no new text.
    let mut groups: HashMap<String, HashMap<String, (u64, Vec<u64>)>> = HashMap::new();
    while let Some(row) = rows.next()? {
        let (method, name) = (row.get_ref(0)?.as_str()?, row.get_ref(1)?.as_str()?);
        if !groups.get(method).is_some_and(|names| names.contains_key(name)) {
            groups.entry(method.to_string()).or_default().insert(name.to_string(), Default::default());
        }
        if let Some((errors, durations)) = groups.get_mut(method).and_then(|names| names.get_mut(name)) {
            *errors += u64::from(row.get::<_, bool>(2)?);
            durations.push(from_db(row.get(3)?));
        }
    }
    let mut found: Vec<RequestLatency> = groups
        .into_iter()
        .flat_map(|(method, names)| names.into_iter().map(move |(name, group)| (method.clone(), name, group)))
        .map(|(method, url_or_path, (errors, mut durations))| {
            durations.sort_unstable();
            let rank = |percent| percentile(&durations, percent);
            RequestLatency { method, url_or_path, count: durations.len() as u64, errors, p50_ms: rank(50), p95_ms: rank(95), p99_ms: rank(99) }
        })
        .collect();
    found.sort_by(|a, b| b.p95_ms.cmp(&a.p95_ms).then(b.count.cmp(&a.count)).then_with(|| (&a.url_or_path, &a.method).cmp(&(&b.url_or_path, &b.method))));
    found.truncate(n as usize);
    Ok(found)
}
