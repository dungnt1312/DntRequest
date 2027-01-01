//! Request log: write and read back, filters, order and paging, body cap, failures to write.

mod request_log_common;

use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_record::{LOG_BODY_LIMIT, LogRecord};
use req_core::request_log_store::RequestLog;
use req_core::request_assertions::AssertionResult;
use request_log_common::{TempDir, new_log, record};
use rusqlite::Connection;

fn full_record() -> LogRecord {
    LogRecord {
        project: Some(ProjectKey::of_dir(std::path::Path::new("C:/work/shop"))),
        caller: "mcp".into(),
        caller_detail: Some("claude-code".into()),
        collection: Some("shop".into()),
        item_path: Some("shop/orders/create".into()),
        environment: Some("dev".into()),
        method: "POST".into(),
        status: Some(503),
        outcome: "http_error".into(),
        error: Some("unavailable".into()),
        request_bytes: 7,
        response_bytes: 9,
        request_headers: vec![("Authorization".into(), "Bearer {{token}}".into())],
        request_body: Some("{\"a\":1}".into()),
        response_headers: vec![("content-type".into(), "text/plain".into())],
        response_body: Some("nope".into()),
        run_id: Some("run-1".into()),
        retried: Some("retried after refreshing token".into()),
        hook_count: 2,
        hook_error: Some("Hook failed: request after: Line 1: no".into()),
        send_id: Some("send-1".into()),
        parent_send_id: Some("send-0".into()),
        sent_by_hook: Some("collection before of shop/orders".into()),
        tests: vec![AssertionResult { name: "status equals 200".into(), actual: Some("503".into()), ..Default::default() }],
        ..record(5_000)
    }
}

#[test]
fn append_flush_query_and_detail_round_trip() {
    let (log, _dir) = new_log();
    let written = full_record();
    log.append(written.clone());
    log.flush();
    let rows = log.query(&LogFilter::default(), 10, 0).unwrap();
    assert_eq!(rows.len(), 1);
    let detail = log.detail(rows[0].id).unwrap().unwrap();
    assert_eq!(detail.row, rows[0]);
    let row = detail.row;
    let read_back = LogRecord {
        at_ms: row.at_ms,
        project: row.project,
        caller: row.caller,
        caller_detail: row.caller_detail,
        collection: row.collection,
        item_path: row.item_path,
        environment: row.environment,
        method: row.method,
        url: row.url,
        host: row.host,
        status: row.status,
        outcome: row.outcome,
        error: row.error,
        duration_ms: row.duration_ms,
        request_bytes: row.request_bytes,
        response_bytes: row.response_bytes,
        request_headers: detail.request_headers,
        request_body: detail.request_body,
        response_headers: detail.response_headers,
        response_body: detail.response_body,
        body_truncated: row.body_truncated,
        run_id: row.run_id,
        tests: detail.tests,
        retried: detail.retried,
        hook_count: row.hook_count,
        hook_error: row.hook_error,
        send_id: row.send_id,
        parent_send_id: row.parent_send_id,
        sent_by_hook: row.sent_by_hook,
        captures: detail.captures,
        values: Vec::new(),
    };
    assert_eq!(read_back, written);
    assert_eq!(log.detail(rows[0].id + 1).unwrap(), None);
    assert_eq!(log.dropped(), 0);
}

#[test]
fn each_filter_field_narrows_the_rows() {
    let (log, _dir) = new_log();
    log.append(record(1_000));
    log.append(full_record());
    log.append(LogRecord { url: "https://api.test/a_b%c\\d".into(), status: None, outcome: "network_error".into(), ..record(9_000) });
    log.flush();
    let times = |filter: LogFilter| -> Vec<u64> {
        let rows = log.query(&filter, 10, 0).unwrap();
        assert_eq!(log.count(&filter).unwrap(), rows.len() as u64, "{filter:?}");
        rows.iter().map(|r| r.at_ms).collect()
    };
    let text = |t: &str| LogFilter { text: Some(t.into()), ..Default::default() };
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(times(LogFilter::default()), [9_000, 5_000, 1_000]);
    assert_eq!(times(LogFilter { from_ms: Some(5_000), ..Default::default() }), [9_000, 5_000]);
    assert_eq!(times(LogFilter { to_ms: Some(5_000), ..Default::default() }), [5_000, 1_000]);
    assert_eq!(times(LogFilter { callers: list(&["mcp", "chat"]), ..Default::default() }), [5_000]);
    assert_eq!(times(LogFilter { outcomes: list(&["ok", "network_error"]), ..Default::default() }), [9_000, 1_000]);
    assert_eq!(times(LogFilter { status_class: Some(5), ..Default::default() }), [5_000]);
    assert_eq!(times(LogFilter { status_class: Some(2), ..Default::default() }), [1_000]);
    assert_eq!(times(LogFilter { collection: Some("shop".into()), ..Default::default() }), [5_000]);
    assert_eq!(times(LogFilter { item_path: Some("shop/orders/create".into()), ..Default::default() }), [5_000]);
    assert_eq!(times(LogFilter { method: Some("post".into()), ..Default::default() }), [5_000]);
    assert_eq!(times(text("ORDERS/CRE")), [5_000], "item path, any case");
    assert_eq!(times(text("API.TEST/users")), [5_000, 1_000], "url");
    // LIKE wildcards and the escape character are plain text.
    for literal in ["a_b", "%c", "c\\d"] {
        assert_eq!(times(text(literal)), [9_000], "{literal}");
    }
    assert_eq!(times(text("u_ers")), Vec::<u64>::new());
    assert_eq!(times(text("' OR 1=1 --")), Vec::<u64>::new());
}

#[test]
fn newest_first_with_paging() {
    let (log, _dir) = new_log();
    for at in [3, 1, 5, 2, 4] {
        log.append(record(at));
    }
    log.flush();
    let page = |offset| log.query(&LogFilter::default(), 2, offset).unwrap().iter().map(|r| r.at_ms).collect::<Vec<_>>();
    assert_eq!(page(0), [5, 4]);
    assert_eq!(page(2), [3, 2]);
    assert_eq!(page(4), [1]);
    assert!(page(6).is_empty());
}

#[test]
fn long_bodies_are_cut_on_a_char_boundary_and_flagged() {
    let (log, _dir) = new_log();
    // 3-byte characters: the limit falls in the middle of one.
    let long = "\u{1ec7}".repeat(100 * 1024);
    log.append(LogRecord { response_body: Some(long.clone()), ..record(1) });
    log.append(LogRecord { request_body: Some("x".repeat(LOG_BODY_LIMIT)), ..record(2) });
    log.flush();
    let rows = log.query(&LogFilter::default(), 10, 0).unwrap();
    assert!(!rows[0].body_truncated, "exactly at the limit is kept whole");
    assert!(rows[1].body_truncated);
    let body = log.detail(rows[1].id).unwrap().unwrap().response_body.unwrap();
    assert_eq!(body.len(), LOG_BODY_LIMIT / 3 * 3);
    assert!(long.starts_with(&body));
}

#[test]
fn dropping_the_store_writes_what_is_queued() {
    let dir = TempDir::new();
    let log = RequestLog::open(&dir.db()).unwrap();
    for at in 0..200 {
        log.append(record(at));
    }
    drop(log);
    assert_eq!(RequestLog::open(&dir.db()).unwrap().count(&LogFilter::default()).unwrap(), 200);
}

#[test]
fn an_invalid_path_is_an_error_not_a_panic() {
    let dir = TempDir::new();
    assert!(RequestLog::open(&dir.0).is_err(), "a folder is not a database");
    let file = dir.0.join("plain");
    std::fs::write(&file, "not a database, long enough to have a wrong header ".repeat(10)).unwrap();
    assert!(RequestLog::open(&file).is_err());
    assert!(RequestLog::open(&file.join("monitor.sqlite")).is_err(), "parent is a file");
}

#[test]
fn a_broken_table_counts_drops() {
    let (log, dir) = new_log();
    Connection::open(dir.db()).unwrap().execute_batch("DROP TABLE request_log").unwrap();
    log.append(record(1));
    log.append(record(2));
    log.flush();
    assert_eq!(log.dropped(), 2);
    assert!(log.query(&LogFilter::default(), 10, 0).is_err());
    assert!(log.clear().is_err());
}

#[test]
fn a_locked_database_drops_the_record_and_recovers() {
    let (log, dir) = new_log();
    let other = Connection::open(dir.db()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = std::time::Instant::now();
    log.append(record(1));
    assert!(started.elapsed().as_millis() < 100, "append must not wait for the lock");
    log.flush();
    assert_eq!(log.dropped(), 1);
    other.execute_batch("ROLLBACK").unwrap();
    log.append(record(2));
    log.flush();
    assert_eq!(log.count(&LogFilter::default()).unwrap(), 1);
    assert_eq!(log.dropped(), 1);
}

/// A log written before runs and assertions existed gets the new columns and keeps its rows.
#[test]
fn an_older_log_file_is_extended() {
    let (log, dir) = new_log();
    log.append(record(1_000));
    drop(log);
    let file = dir.0.join("monitor.sqlite");
    let connection = Connection::open(&file).unwrap();
    connection.execute_batch("DROP INDEX request_log_run").unwrap();
    for column in ["run_id", "tests_passed", "tests_failed", "tests", "captures", "retried"] {
        connection.execute_batch(&format!("ALTER TABLE request_log DROP COLUMN {column}")).unwrap();
    }
    drop(connection);
    let log = RequestLog::open(&file).unwrap();
    log.append(LogRecord { run_id: Some("run-2".into()), ..record(2_000) });
    log.flush();
    assert_eq!(log.count(&LogFilter::default()).unwrap(), 2);
    let of_run = log.query(&LogFilter { run_id: Some("run-2".into()), ..Default::default() }, 5, 0).unwrap();
    assert_eq!((of_run.len(), of_run[0].at_ms), (1, 2_000));
}
