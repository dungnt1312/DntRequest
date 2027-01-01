//! Statistics on a fixed data set with known answers, and timings on 20 000 rows.

mod request_log_common;

use req_core::request_log_filter::LogFilter;
use req_core::request_log_record::LogRecord;
use req_core::request_log_stats::{Bucket, FailingRequest, Kpis, buckets, kpis, top_failing};
use req_core::request_log_store::RequestLog;
use request_log_common::{TempDir, new_log, record};
use std::time::{Duration, Instant};

/// 20 sent requests (10, 20 .. 200 ms; 3 HTTP errors, 2 network errors), 1 blocked, 1 denied.
fn fixed_set() -> (RequestLog, TempDir) {
    let (log, dir) = new_log();
    for i in 1..=20u64 {
        let (outcome, status) = match i {
            1..=3 => ("http_error", Some(500)),
            4..=5 => ("network_error", None),
            _ => ("ok", Some(200)),
        };
        let item = match i {
            1 | 2 | 6 | 7 => Some("shop/a"),
            3 => Some("shop/b"),
            _ => None,
        };
        let caller = ["user", "chat", "mcp", "schedule"][(i % 4) as usize];
        log.append(LogRecord {
            caller: caller.into(),
            outcome: outcome.into(),
            status,
            item_path: item.map(String::from),
            url: format!("https://api.test/list?page={i}"),
            duration_ms: i * 10,
            ..record(i * 100)
        });
    }
    for (at, outcome) in [(5_100, "blocked"), (5_200, "denied")] {
        log.append(LogRecord { outcome: outcome.into(), status: None, duration_ms: 9_999, ..record(at) });
    }
    log.flush();
    (log, dir)
}

#[test]
fn kpis_of_the_fixed_set() {
    let (log, _dir) = fixed_set();
    let all = kpis(&log, &LogFilter::default()).unwrap();
    let expected = Kpis { requests: 22, errors: 5, error_rate: 0.25, p50_ms: 100, p95_ms: 190, p99_ms: 200, avg_ms: 105, blocked: 1, denied: 1, cancelled: 0 };
    assert_eq!(all, expected);
    let nothing = LogFilter { from_ms: Some(1_000_000), ..Default::default() };
    assert_eq!(kpis(&log, &nothing).unwrap(), Kpis::default());
    let one = LogFilter { from_ms: Some(700), to_ms: Some(700), ..Default::default() };
    assert_eq!(kpis(&log, &one).unwrap(), Kpis { requests: 1, p50_ms: 70, p95_ms: 70, p99_ms: 70, avg_ms: 70, ..Kpis::default() });
}

#[test]
fn buckets_fill_the_range_and_add_up() {
    let (log, _dir) = fixed_set();
    let range = LogFilter { from_ms: Some(0), to_ms: Some(5_999), ..Default::default() };
    let found = buckets(&log, &range, 1_000).unwrap();
    assert_eq!(found.iter().map(|b| b.at_ms).collect::<Vec<_>>(), [0, 1_000, 2_000, 3_000, 4_000, 5_000]);
    let total: u32 = found.iter().map(|b| b.user + b.chat + b.mcp + b.schedule).sum();
    assert_eq!(total, 22);
    assert_eq!(found[0], Bucket { at_ms: 0, user: 2, chat: 3, mcp: 2, schedule: 2 });
    assert_eq!(found[3], Bucket { at_ms: 3_000, ..Bucket::default() });
    assert_eq!(found[5].user, 2);

    // Without both bounds only the buckets that have requests come back.
    let open = buckets(&log, &LogFilter::default(), 1_000).unwrap();
    assert_eq!(open.iter().map(|b| b.at_ms).collect::<Vec<_>>(), [0, 1_000, 2_000, 5_000]);

    let empty = LogFilter { from_ms: Some(10_000), to_ms: Some(12_000), ..Default::default() };
    assert_eq!(buckets(&log, &empty, 1_000).unwrap().len(), 3);
    let reversed = LogFilter { from_ms: Some(2), to_ms: Some(1), ..Default::default() };
    assert!(buckets(&log, &reversed, 1_000).unwrap().is_empty());
    assert!(buckets(&log, &range, 0).is_err());
    let huge = LogFilter { from_ms: Some(0), to_ms: Some(u64::MAX), ..Default::default() };
    assert!(buckets(&log, &huge, 1).is_err());
}

#[test]
fn top_failing_is_ordered_by_failures_then_rate() {
    let (log, _dir) = fixed_set();
    let failing = |name: &str, failures, total| FailingRequest { method: "GET".into(), url_or_path: name.into(), failures, total };
    let top = top_failing(&log, &LogFilter::default(), 10).unwrap();
    // Unsaved requests group by URL without the query; blocked and denied are not counted.
    let expected = [failing("https://api.test/list", 2, 15), failing("shop/a", 2, 4), failing("shop/b", 1, 1)];
    assert_eq!(top, [expected[1].clone(), expected[0].clone(), expected[2].clone()]);
    assert_eq!(top_failing(&log, &LogFilter::default(), 1).unwrap(), [expected[1].clone()]);
    let ok_only = LogFilter { outcomes: vec!["ok".into()], ..Default::default() };
    assert!(top_failing(&log, &ok_only, 5).unwrap().is_empty());
}

#[test]
fn twenty_thousand_rows_stay_fast() {
    let (log, _dir) = new_log();
    let started = Instant::now();
    for i in 0..20_000u64 {
        let failed = i % 10 == 0;
        log.append(LogRecord {
            collection: Some(format!("c{}", i % 5)),
            item_path: Some(format!("c{}/r{}", i % 5, i % 50)),
            outcome: if failed { "http_error" } else { "ok" }.into(),
            status: Some(if failed { 500 } else { 200 }),
            duration_ms: i % 1_000,
            response_body: Some("z".repeat(2_000)),
            ..record(i)
        });
    }
    println!("queued 20000 rows in {:?}", started.elapsed());
    log.flush();
    println!("written 20000 rows after {:?}", started.elapsed());
    assert_eq!(log.dropped(), 0);

    let filter = LogFilter { collection: Some("c0".into()), outcomes: vec!["http_error".into()], text: Some("/r1".into()), ..Default::default() };
    let timed = |label: &str, work: &dyn Fn()| {
        let started = Instant::now();
        work();
        let took = started.elapsed();
        println!("{label}: {took:?}");
        assert!(took < Duration::from_secs(1), "{label} took {took:?}");
    };
    timed("filtered query", &|| assert!(!log.query(&filter, 100, 0).unwrap().is_empty()));
    timed("filtered count", &|| assert!(log.count(&filter).unwrap() > 0));
    timed("unfiltered kpis", &|| assert_eq!(kpis(&log, &LogFilter::default()).unwrap().requests, 20_000));
    timed("filtered kpis", &|| assert!(kpis(&log, &filter).unwrap().errors > 0));
    timed("buckets", &|| assert_eq!(buckets(&log, &LogFilter::default(), 1_000).unwrap().len(), 20));
    timed("top failing", &|| assert_eq!(top_failing(&log, &LogFilter::default(), 5).unwrap().len(), 5));
}
