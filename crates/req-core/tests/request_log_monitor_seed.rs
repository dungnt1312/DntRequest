//! Not a check of behaviour: fills a scratch profile's `monitor.sqlite` for screenshots of the
//! Monitor view and prints how long its queries take. Run by hand:
//! `REQ_STUDIO_SEED_DIR=<dir> REQ_STUDIO_SEED_ROWS=100000 cargo test -p req-core --test
//! request_log_monitor_seed -- --ignored --nocapture`

use req_core::app_paths::now_ms;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_record::LogRecord;
use req_core::request_log_latency::{latency_buckets, request_latency};
use req_core::request_log_stats::{buckets, kpis, top_failing};
use req_core::request_log_store::RequestLog;
use std::path::PathBuf;
use std::time::Instant;

const HOUR: u64 = 3_600_000;

/// Deterministic noise, so two runs draw the same pictures.
fn noise(state: &mut u64) -> u64 {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *state >> 33
}

fn record(i: u64, rows: u64, now: u64, state: &mut u64) -> LogRecord {
    const REQUESTS: [(&str, &str, &str); 7] = [
        ("GET", "shop/orders/list orders", "/orders?page=1"),
        ("POST", "shop/orders/create order", "/orders"),
        ("GET", "shop/users/current user", "/users/me"),
        ("PUT", "shop/users/update profile", "/users/42"),
        ("DELETE", "billing/invoices/void invoice", "/invoices/9001"),
        ("GET", "billing/reports/monthly revenue report with a very long name", "/reports/revenue?from=2026-01-01&to=2026-12-31"),
        ("PATCH", "billing/invoices/mark paid", "/invoices/9001/status"),
    ];
    let (method, item, route) = REQUESTS[(noise(state) % 7) as usize];
    // Half of the rows in the last day, the rest over the week; denser at some hours.
    let span = if i % 2 == 0 { 23 * HOUR } else { 167 * HOUR };
    let mut age = noise(state) % span;
    if (age / HOUR) % 5 == 0 {
        age /= 2;
    }
    // The newest rows are spread over the last minutes.
    if i + 40 > rows {
        age = (rows - i) * 20_000;
    }
    let caller = ["user", "user", "user", "chat", "chat", "mcp", "schedule"][(noise(state) % 7) as usize];
    let roll = noise(state) % 100;
    let (outcome, status, error) = match roll {
        0..=79 => ("ok", Some(200), None),
        80..=87 => ("http_error", Some([401, 404, 422, 500, 503][(noise(state) % 5) as usize]), None),
        88..=91 => ("network_error", None, Some("error sending request: connection refused")),
        92..=95 => ("blocked", None, Some("Blocked: {{token}} may not be sent to api.unknown.test")),
        96..=98 => ("denied", None, Some("Denied: the send was not confirmed")),
        _ => ("ok", Some(304), None),
    };
    let answered = status.is_some();
    LogRecord {
        at_ms: now.saturating_sub(age),
        caller: caller.into(),
        caller_detail: match caller {
            "chat" => Some("Check yesterday's orders".into()),
            "mcp" => Some("claude-code".into()),
            _ => None,
        },
        collection: Some(item.split('/').next().unwrap_or_default().into()),
        item_path: (i % 9 != 0).then(|| item.into()),
        environment: Some("staging".into()),
        method: method.into(),
        url: format!("https://api.shop.test/v2{route}"),
        host: "api.shop.test".into(),
        status,
        outcome: outcome.into(),
        error: error.map(Into::into),
        duration_ms: if answered { 20 + noise(state) % 400 + if roll % 17 == 0 { 2400 } else { 0 } } else { noise(state) % 30 },
        request_bytes: 46,
        response_bytes: if answered { 180 + noise(state) % 90_000 } else { 0 },
        request_headers: vec![("Authorization".into(), "Bearer {{token}}".into()), ("Accept".into(), "application/json".into()), ("X-Request-Id".into(), format!("req-{i}"))],
        request_body: (method != "GET").then(|| r#"{"customer":"c-1042","items":[{"sku":"A-1","qty":2}]}"#.into()),
        response_headers: if answered { vec![("content-type".into(), "application/json".into()), ("x-ratelimit-remaining".into(), "97".into())] } else { Vec::new() },
        response_body: answered.then(|| format!(r#"{{"id":{i},"status":"{outcome}",{},"note":"Delivery between nine and twelve, leave with the neighbour if nobody answers the door","lines":[{{"sku":"A-1","qty":2}},{{"sku":"B-7","qty":1}}]}}"#, if i % 11 == 0 { r#""total":null"#.to_string() } else { format!(r#""total":{}"#, 100 + age / HOUR % 24 * 3 + noise(state) % 25) })),
        body_truncated: false,
        ..Default::default()
    }
}

#[test]
#[ignore = "fills a folder named by REQ_STUDIO_SEED_DIR"]
fn seed_and_time_the_monitor_queries() {
    let Some(dir) = std::env::var_os("REQ_STUDIO_SEED_DIR").map(PathBuf::from) else { return };
    let rows: u64 = std::env::var("REQ_STUDIO_SEED_ROWS").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    std::fs::create_dir_all(&dir).unwrap();
    let log = RequestLog::open(&dir.join("monitor.sqlite")).unwrap();
    log.clear().unwrap();
    let (now, mut state) = (now_ms(), 7);
    for i in 0..rows {
        log.append(record(i, rows, now, &mut state));
        if i % 5000 == 4999 {
            log.flush();
        }
    }
    log.flush();
    assert_eq!(log.dropped(), 0);

    for (name, hours, width) in [("1h", 1, 300_000), ("24h", 24, HOUR), ("7d", 168, 6 * HOUR)] {
        let now = now_ms();
        let filter = LogFilter { from_ms: Some(now - hours * HOUR), to_ms: Some(now), ..LogFilter::default() };
        let text = LogFilter { text: Some("invoices".into()), callers: vec!["mcp".into()], ..filter.clone() };
        let total = Instant::now();
        macro_rules! timed {
            ($label:literal, $call:expr) => {{
                let start = Instant::now();
                let value = $call.unwrap();
                println!("{name:>3} {:<12} {:>8.1} ms", $label, start.elapsed().as_secs_f64() * 1000.0);
                value
            }};
        }
        timed!("kpis", kpis(&log, &filter));
        timed!("buckets", buckets(&log, &filter, width));
        timed!("latency", latency_buckets(&log, &filter, width));
        timed!("by request", request_latency(&log, &filter, 200));
        timed!("top_failing", top_failing(&log, &filter, 5));
        let matching = timed!("count", log.count(&filter));
        let found = timed!("query 200", log.query(&filter, 200, 0));
        println!("{name:>3} all of the above {:.1} ms, {matching} rows in range", total.elapsed().as_secs_f64() * 1000.0);
        timed!("filtered cnt", log.count(&text));
        timed!("filtered 200", log.query(&text, 200, 0));
        if let Some(row) = found.first() {
            timed!("detail", log.detail(row.id));
        }
    }
}
