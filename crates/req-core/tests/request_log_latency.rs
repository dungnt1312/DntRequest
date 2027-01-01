//! Latency percentiles on known data, with filters, and on 100 000 rows; and the tables of value
//! panels added to a log file of an earlier version.

mod request_log_common;

use req_core::request_log_filter::LogFilter;
use req_core::request_log_latency::{LatencyBucket, RequestLatency, latency_buckets, request_latency};
use req_core::request_log_record::LogRecord;
use req_core::request_log_stats::kpis;
use req_core::request_log_store::RequestLog;
use request_log_common::{TempDir, new_log, record};
use rusqlite::Connection;
use std::time::Instant;

fn sent(at_ms: u64, item: &str, duration_ms: u64) -> LogRecord {
    LogRecord { item_path: Some(item.into()), collection: Some("shop".into()), duration_ms, ..record(at_ms) }
}

#[test]
fn percentiles_per_bucket_and_per_request() {
    let (log, _dir) = new_log();
    // 1..=100 ms in the first second, shuffled; two sends in the third.
    for i in 0..100u64 {
        log.append(LogRecord { caller: if i < 50 { "user" } else { "mcp" }.into(), ..sent(i, "shop/a", (i * 37) % 100 + 1) });
    }
    log.append(LogRecord { outcome: "http_error".into(), status: Some(500), ..sent(2_000, "shop/b", 400) });
    log.append(sent(2_001, "shop/b", 200));
    log.append(LogRecord { outcome: "denied".into(), status: None, ..sent(2_002, "shop/b", 9_999) });
    log.append(LogRecord { method: "POST".into(), url: "https://api.test/raw?x=1".into(), duration_ms: 300, ..record(2_003) });
    log.flush();
    let range = LogFilter { from_ms: Some(0), to_ms: Some(2_999), ..Default::default() };
    let found = latency_buckets(&log, &range, 1_000).unwrap();
    assert_eq!(found[0], LatencyBucket { at_ms: 0, count: 100, avg_ms: 51, p50_ms: 50, p95_ms: 95, p99_ms: 99 });
    assert_eq!(found[1], LatencyBucket { at_ms: 1_000, ..Default::default() });
    assert_eq!((found[2].count, found[2].p50_ms, found[2].p95_ms, found.len()), (3, 300, 400, 3));

    let rows = request_latency(&log, &range, 10).unwrap();
    let row = |method: &str, name: &str, count, errors, p50_ms, p95_ms, p99_ms| RequestLatency { method: method.into(), url_or_path: name.into(), count, errors, p50_ms, p95_ms, p99_ms };
    assert_eq!(rows, [row("GET", "shop/b", 2, 1, 200, 400, 400), row("POST", "https://api.test/raw", 1, 0, 300, 300, 300), row("GET", "shop/a", 100, 0, 50, 95, 99)]);
    assert_eq!(rows[0].error_rate(), 0.5);
    assert_eq!(request_latency(&log, &range, 1).unwrap().len(), 1);

    let mcp = LogFilter { callers: vec!["mcp".into()], text: Some("shop/a".into()), ..range };
    assert_eq!(request_latency(&log, &mcp, 10).unwrap()[0].count, 50);
    assert_eq!(latency_buckets(&log, &mcp, 1_000).unwrap().iter().map(|b| b.count).sum::<u64>(), 50);
    let all = kpis(&log, &LogFilter::default()).unwrap();
    assert_eq!((all.p50_ms, all.p95_ms, all.p99_ms, all.avg_ms), (52, 98, 300, 58));
}

#[test]
fn a_hundred_thousand_rows_are_counted_right() {
    const ROWS: u64 = 100_000;
    let (log, _dir) = new_log();
    for i in 0..ROWS {
        log.append(sent(i * 60, ["shop/a", "shop/b", "shop/c", "shop/d"][(i % 4) as usize], (i * 7_919) % ROWS));
        if i % 10_000 == 0 {
            log.flush();
        }
    }
    log.flush();
    assert_eq!(log.dropped(), 0);
    let range = LogFilter { from_ms: Some(0), to_ms: Some(ROWS * 60 - 1), ..Default::default() };
    // Every duration from 0 to 99 999 stands there once.
    let start = Instant::now();
    let numbers = kpis(&log, &range).unwrap();
    println!("kpis {:?}", start.elapsed());
    assert_eq!((numbers.requests, numbers.p50_ms, numbers.p95_ms, numbers.p99_ms), (ROWS, 49_999, 94_999, 98_999));
    let start = Instant::now();
    let bars = latency_buckets(&log, &range, 250_000).unwrap();
    println!("latency_buckets {:?}", start.elapsed());
    assert_eq!((bars.len(), bars.iter().map(|b| b.count).sum::<u64>()), (24, ROWS));
    let start = Instant::now();
    let rows = request_latency(&log, &range, 50).unwrap();
    println!("request_latency {:?}", start.elapsed());
    assert_eq!((rows.len(), rows.iter().map(|r| r.count).sum::<u64>()), (4, ROWS));
    // Each request has every fourth duration: its p95 is 5 000 below the top, give or take one step.
    assert!(rows.iter().all(|r| (94_990..=95_000).contains(&r.p95_ms)) && rows.windows(2).all(|w| w[0].p95_ms >= w[1].p95_ms), "{rows:?}");
}

/// The file as v0.1 made it, written out here so that it stays what it was.
const OLD_SCHEMA: &str = "
CREATE TABLE request_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, caller TEXT NOT NULL, caller_detail TEXT, collection TEXT,
    item_path TEXT, environment TEXT, method TEXT NOT NULL, url TEXT NOT NULL, host TEXT NOT NULL, status INTEGER,
    outcome TEXT NOT NULL, error TEXT, duration_ms INTEGER NOT NULL, request_bytes INTEGER NOT NULL, response_bytes INTEGER NOT NULL,
    body_truncated INTEGER NOT NULL, request_headers TEXT NOT NULL, response_headers TEXT NOT NULL, request_body TEXT, response_body TEXT
);
CREATE INDEX request_log_at ON request_log (at_ms);
CREATE TABLE metric_sample (panel TEXT NOT NULL, at_ms INTEGER NOT NULL, x TEXT NOT NULL, y REAL NOT NULL);
INSERT INTO metric_sample VALUES ('shop/orders', 5, 'mon', 3.5);
INSERT INTO request_log (at_ms, caller, method, url, host, status, outcome, duration_ms, request_bytes, response_bytes, body_truncated, request_headers, response_headers, response_body)
VALUES (5, 'user', 'GET', 'https://api.test/a', 'api.test', 200, 'ok', 12, 0, 9, 0, '[]', '[]', '{\"n\": 1}'),
       (6, 'mcp', 'GET', 'https://api.test/b', 'api.test', 500, 'http_error', 40, 0, 2, 0, '[]', '[]', NULL);
";

#[test]
fn an_older_log_file_is_taken_over_in_place() {
    let dir = TempDir::new();
    Connection::open(dir.db()).unwrap().execute_batch(OLD_SCHEMA).unwrap();
    for _ in 0..2 {
        // The second time everything is there already.
        let log = RequestLog::open(&dir.db()).unwrap();
        let rows = log.query(&LogFilter::default(), 10, 0).unwrap();
        assert_eq!(rows.iter().map(|r| (r.at_ms, r.duration_ms)).collect::<Vec<_>>(), [(6, 40), (5, 12)]);
        assert_eq!(log.detail(rows[1].id).unwrap().unwrap().response_body.as_deref(), Some("{\"n\": 1}"));
        let project = req_core::project_ref::ProjectKey::of_dir(std::path::Path::new("C:/work"));
        log.take_over_old_samples(&project, "shop/orders").unwrap();
        assert_eq!(log.latest_samples(&project, "shop/orders").unwrap(), [(5, "mon".to_string(), 3.5)]);
        assert_eq!(kpis(&log, &LogFilter::default()).unwrap().p99_ms, 40);
    }
    let connection = Connection::open(dir.db()).unwrap();
    let count: i64 = connection.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name IN ('value_metric', 'value_reading', 'value_reading_follows_log')", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 3);
}
