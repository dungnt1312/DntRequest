//! Reports from the request log: the filtered rows as CSV, and a summary (KPIs, requests per
//! hour, top failing and slowest requests, numbers of value panels) as Markdown or one self-contained HTML page. Everything comes from
//! the log, which only holds masked values.

use crate::request_log_filter::LogFilter;
use crate::request_log_query::LogRow;
use crate::request_log_stats::{Bucket, FailingRequest, Kpis, buckets, kpis, top_failing};
use crate::request_log_latency::{RequestLatency, request_latency};
use crate::request_log_store::RequestLog;
use crate::response_value_rule::ValueSource;
use crate::response_value_series::ValueReport;
use anyhow::Result;

/// Most rows one CSV holds.
const CSV_ROWS: u32 = 200_000;
const PAGE: u32 = 5_000;
const HOUR_MS: u64 = 3_600_000;
const TOP: u32 = 20;

/// The numbers of a summary report.
pub struct Summary {
    pub kpis: Kpis,
    /// Width of a row of the time table.
    pub step_ms: u64,
    /// Only the steps that had requests.
    pub steps: Vec<Bucket>,
    pub failing: Vec<FailingRequest>,
    pub latency: Vec<RequestLatency>,
    pub values: Vec<ValueReport>,
}

/// `values` = those of `value_reports` for the same filter.
pub fn summary(log: &RequestLog, filter: &LogFilter, values: Vec<ValueReport>) -> Result<Summary> {
    log.flush();
    // Per hour, or per day when the range is longer than the bucket limit allows.
    let span = match (filter.from_ms, filter.to_ms) {
        (Some(from), Some(to)) => to.saturating_sub(from),
        _ => 0,
    };
    let step_ms = if span / HOUR_MS < 2_000 { HOUR_MS } else { 24 * HOUR_MS };
    let mut steps = buckets(log, filter, step_ms)?;
    steps.retain(|b| b.user + b.chat + b.mcp + b.schedule > 0);
    Ok(Summary { kpis: kpis(log, filter)?, step_ms, steps, failing: top_failing(log, filter, TOP)?, latency: request_latency(log, filter, TOP)?, values })
}

/// Newest first, at most `CSV_ROWS`.
fn all_rows(log: &RequestLog, filter: &LogFilter) -> Result<Vec<LogRow>> {
    log.flush();
    let mut rows = Vec::new();
    while rows.len() < CSV_ROWS as usize {
        let page = log.query(filter, PAGE, rows.len() as u32)?;
        let last = page.len() < PAGE as usize;
        rows.extend(page);
        if last {
            break;
        }
    }
    Ok(rows)
}

/// Quoted when needed. A leading `=`, `+`, `-` or `@`, also in full width or behind a tab or line break, gets an apostrophe: a spreadsheet would run
/// it as a formula, and URLs and error texts come from servers and agents.
fn field(text: &str) -> String {
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r', '\n', '\u{ff1d}', '\u{ff0b}', '\u{ff0d}', '\u{ff20}']) { format!("'{text}") } else { text.to_string() };
    if text.contains([',', '"', '\n', '\r']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

const CSV_HEADER: &str = "time_utc,caller,caller_detail,collection,request,environment,method,url,status,outcome,duration_ms,request_bytes,response_bytes,error";

const VALUES_HEADER: &str = "panel,request,environment,source,path,aggregation,unit,bucket_start_utc,value";

/// A second table under the rows, after an empty line; without value panels the file is the rows only.
fn values_csv(values: &[ValueReport], out: &mut String) {
    if values.is_empty() {
        return;
    }
    out.push_str(&format!("\r\n{VALUES_HEADER}\r\n"));
    for ValueReport { panel, rule, series } in values {
        let source = if rule.source == ValueSource::Body { "body" } else { "header" };
        let about = [&panel.title, &panel.request, panel.environment.as_deref().unwrap_or_default(), source, &rule.path, rule.aggregate.name(), &rule.unit].map(field).join(",");
        for point in &series.points {
            out.push_str(&format!("{about},{},{}\r\n", utc_time(point.at_ms), point.y));
        }
    }
}

pub fn csv(log: &RequestLog, filter: &LogFilter, values: &[ValueReport]) -> Result<String> {
    let mut out = String::from(CSV_HEADER);
    out.push_str("\r\n");
    for row in all_rows(log, filter)? {
        let optional = |v: &Option<String>| v.clone().unwrap_or_default();
        let cells = [
            utc_time(row.at_ms),
            row.caller,
            optional(&row.caller_detail),
            optional(&row.collection),
            optional(&row.item_path),
            optional(&row.environment),
            row.method,
            row.url,
            row.status.map_or_else(String::new, |s| s.to_string()),
            row.outcome,
            row.duration_ms.to_string(),
            row.request_bytes.to_string(),
            row.response_bytes.to_string(),
            optional(&row.error),
        ];
        out.push_str(&cells.map(|c| field(&c)).join(","));
        out.push_str("\r\n");
    }
    values_csv(values, &mut out);
    Ok(out)
}

/// `2026-12-28 14:03:09` in UTC.
pub fn utc_time(ms: u64) -> String {
    let seconds = ms / 1000;
    let (days, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    // Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}
