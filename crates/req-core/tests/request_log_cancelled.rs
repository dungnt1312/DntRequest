//! A send the user stopped is no failure of the server: it has an outcome of its own in the request log, and the
//! error rate, the failing requests and the percentiles leave it out. Time-outs and network errors still count.

mod common;

use common::{Fixture, path};
use req_core::caller_policy::Caller;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_latency::{latency_buckets, request_latency};
use req_core::request_log_record::LogRecord;
use req_core::request_log_stats::{kpis, top_failing};
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::request_settings::RequestSettings;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use rusqlite::Connection;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

fn outcomes(log: &RequestLog, filter: &LogFilter) -> Vec<(String, String)> {
    log.query(filter, 100, 0).unwrap().into_iter().map(|row| (row.item_path.unwrap_or_default(), row.outcome)).collect()
}

#[test]
fn a_stopped_send_is_logged_as_cancelled_and_other_failures_as_such() {
    // Takes connections, never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    // Nobody listens on this one any more.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let f = Fixture::new();
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let send = |name: &str, port: u16, cancel: Option<Arc<AtomicBool>>| {
        let doc = RequestDoc { url: format!("http://127.0.0.1:{port}/"), settings: RequestSettings { timeout_seconds: Some(1), ..Default::default() }, ..Default::default() };
        let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
        (ctx.log, ctx.cancel) = (Some(log.clone()), cancel);
        let outcome = send_saved(&ctx, &path(&format!("shop/{name}")), &doc, None, Caller::User);
        assert!(matches!(outcome, SendOutcome::Failed { .. }));
    };
    let stop = Arc::new(AtomicBool::new(false));
    let user = stop.clone();
    let click = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        user.store(true, Ordering::Relaxed);
    });
    send("stopped", port, Some(stop));
    click.join().unwrap();
    send("slow", port, None);
    send("gone", gone, None);
    log.flush();

    let row = |name: &str, outcome: &str| (format!("shop/{name}"), outcome.to_string());
    assert_eq!(outcomes(&log, &LogFilter::default()), [row("gone", "network_error"), row("slow", "network_error"), row("stopped", "cancelled")]);
    let only = LogFilter { outcomes: vec!["cancelled".into()], ..Default::default() };
    assert_eq!(outcomes(&log, &only), [row("stopped", "cancelled")]);
    let numbers = kpis(&log, &LogFilter::default()).unwrap();
    assert_eq!((numbers.requests, numbers.errors, numbers.error_rate, numbers.cancelled), (3, 2, 1.0, 1));
    let failing: Vec<String> = top_failing(&log, &LogFilter::default(), 10).unwrap().into_iter().map(|f| f.url_or_path).collect();
    assert!(failing.len() == 2 && !failing.contains(&"shop/stopped".to_string()), "{failing:?}");
}

/// The file as v0.1 made it, with a send that was cancelled at the time.
const OLD_FILE: &str = "
CREATE TABLE request_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, caller TEXT NOT NULL, caller_detail TEXT, collection TEXT,
    item_path TEXT, environment TEXT, method TEXT NOT NULL, url TEXT NOT NULL, host TEXT NOT NULL, status INTEGER,
    outcome TEXT NOT NULL, error TEXT, duration_ms INTEGER NOT NULL, request_bytes INTEGER NOT NULL, response_bytes INTEGER NOT NULL,
    body_truncated INTEGER NOT NULL, request_headers TEXT NOT NULL, response_headers TEXT NOT NULL, request_body TEXT, response_body TEXT
);
INSERT INTO request_log (at_ms, caller, item_path, method, url, host, status, outcome, error, duration_ms, request_bytes, response_bytes, body_truncated, request_headers, response_headers)
VALUES (1, 'user', 'shop/a', 'GET', 'https://api.test/a', 'api.test', NULL, 'network_error', 'Cancelled', 0, 0, 0, 0, '[]', '[]'),
       (2, 'user', 'shop/a', 'GET', 'https://api.test/a', 'api.test', 200, 'ok', NULL, 10, 0, 0, 0, '[]', '[]');
";

#[test]
fn an_older_file_keeps_its_rows_and_new_ones_are_told_apart() {
    let f = Fixture::new();
    std::fs::create_dir_all(&f.dir).unwrap();
    let file = f.dir.join("monitor.sqlite");
    Connection::open(&file).unwrap().execute_batch(OLD_FILE).unwrap();
    let log = RequestLog::open(&file).unwrap();
    let add = |at_ms: u64, outcome: &str, status: Option<u16>, duration_ms: u64| {
        log.append(LogRecord { at_ms, caller: "user".into(), item_path: Some("shop/a".into()), method: "GET".into(), url: "https://api.test/a".into(), outcome: outcome.into(), status, duration_ms, ..Default::default() })
    };
    add(3, "cancelled", None, 60_000);
    add(4, "ok", Some(200), 20);
    log.flush();
    let rows: Vec<(u64, String)> = log.query(&LogFilter::default(), 10, 0).unwrap().into_iter().map(|row| (row.at_ms, row.outcome)).collect();
    assert_eq!(rows, [(4, "ok".into()), (3, "cancelled".into()), (2, "ok".into()), (1, "network_error".into())]);

    let all = LogFilter { from_ms: Some(0), to_ms: Some(9), ..Default::default() };
    let numbers = kpis(&log, &all).unwrap();
    assert_eq!((numbers.requests, numbers.errors, numbers.cancelled), (4, 1, 1));
    // Without the minute the user waited before the click.
    assert_eq!((numbers.p50_ms, numbers.p95_ms, numbers.p99_ms, numbers.avg_ms), (10, 20, 20, 10));
    assert!((numbers.error_rate - 1. / 3.).abs() < 1e-9);
    let bars = latency_buckets(&log, &all, 10).unwrap();
    assert_eq!((bars[0].count, bars[0].p99_ms), (3, 20));
    let slowest = request_latency(&log, &all, 10).unwrap();
    assert_eq!((slowest[0].count, slowest[0].errors, slowest[0].p99_ms), (3, 1, 20));
    assert_eq!(top_failing(&log, &all, 10).unwrap()[0].total, 3);
}
