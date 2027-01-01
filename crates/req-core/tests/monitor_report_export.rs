//! Reports hold what the log holds (masked), escape it, and add up.

mod common;

use common::{Fixture, TOKEN, echo_server, run};
use req_core::caller_policy::Caller;
use req_core::monitor_report_export::{csv, summary, utc_time};
use req_core::monitor_report_summary::{html, markdown};
use req_core::request_log_filter::LogFilter;
use req_core::request_log_record::LogRecord;
use req_core::request_log_store::RequestLog;
use serde_json::json;
use std::sync::Arc;

#[test]
fn reports_are_masked_escaped_and_filtered() {
    let f = Fixture::new();
    let (base, port, _) = echo_server();
    f.shop_dev(&base, port);
    let log = Arc::new(RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap());
    let mut chat = f.context(Caller::Chat);
    chat.log = Some(log.clone());
    for url in ["{{base}}/fine/{{token}}", "{{base}}/missing?q=<b>|x,y"] {
        run(&chat, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": url, "headers": [{"key": "X-Key", "value": "{{token}}"}]}}));
    }
    log.append(LogRecord { at_ms: req_core::app_paths::now_ms(), caller: "mcp".into(), method: "GET".into(), url: "=cmd()".into(), outcome: "network_error".into(), error: Some("a \"quoted\"\nline".into()), ..Default::default() });

    let filter = LogFilter { from_ms: Some(0), to_ms: Some(u64::MAX / 2), ..Default::default() };
    // A range this long is cut into days, which still exceeds the bucket limit: use a day.
    let filter = LogFilter { from_ms: Some(req_core::app_paths::now_ms() - 3_600_000), to_ms: Some(req_core::app_paths::now_ms()), ..filter };
    let text = csv(&log, &filter, &[]).unwrap();
    assert_eq!(text.matches("\r\n").count(), 4, "{text}");
    assert!(text.contains(",'=cmd(),") && text.contains("\"a \"\"quoted\"\"\nline\""), "{text}");
    let numbers = summary(&log, &filter, Vec::new()).unwrap();
    assert_eq!((numbers.kpis.requests, numbers.kpis.errors, numbers.failing.len()), (3, 2, 2));
    let (md, page) = (markdown(&numbers, "Last <hour>"), html(&numbers, "Last <hour>"));
    assert!(md.contains("| Requests | 3 |") && md.contains("Last &lt;hour>"), "{md}");
    assert!(page.contains("<p>Last &lt;hour&gt;</p>") && !page.contains("<b>") && !page.contains("<script"), "{page}");
    for report in [&text, &md, &page] {
        assert!(!report.contains(TOKEN), "{report}");
    }
    let only_chat = LogFilter { callers: vec!["chat".into()], ..filter };
    assert_eq!(summary(&log, &only_chat, Vec::new()).unwrap().kpis.requests, 2);
}

#[test]
fn utc_times_are_calendar_dates() {
    assert_eq!(utc_time(0), "1970-01-01 00:00:00");
    assert_eq!(utc_time(1_709_164_800_000), "2024-02-29 00:00:00");
    assert_eq!(utc_time(1_798_466_589_000), "2026-12-28 14:03:09");
}

/// A report is opened in viewers that load pictures, and in spreadsheets that run formulas.
#[test]
fn text_of_an_agent_is_only_text_in_every_report() {
    let f = Fixture::new();
    let log = RequestLog::open(&f.dir.join("monitor.sqlite")).unwrap();
    let now = req_core::app_paths::now_ms();
    for path in ["![](https://evil.example/p.png)", "[text](https://evil.example)", "<img src=x onerror='a'>", "`a` *b* __c__ | d"] {
        log.append(LogRecord { at_ms: now, caller: "mcp".into(), method: "GET".into(), item_path: Some(path.into()), url: path.into(), outcome: "network_error".into(), ..Default::default() });
    }
    for start in ["=", "+", "-", "@", "\t", "\r", "\n", "\u{ff1d}"] {
        log.append(LogRecord { at_ms: now, caller: "mcp".into(), method: "GET".into(), url: format!("{start}cmd"), outcome: "network_error".into(), ..Default::default() });
    }
    let filter = LogFilter { from_ms: Some(now - 3_600_000), to_ms: Some(now + 1), ..Default::default() };
    let numbers = summary(&log, &filter, Vec::new()).unwrap();
    let md = markdown(&numbers, "Last hour");
    for live in ["![", "](", "<img", " `", " *b", "__c"] {
        assert!(!md.contains(live), "{live}: {md}");
    }
    assert!(md.contains("evil.example"), "{md}");
    let page = html(&numbers, "Last hour");
    assert!(!page.contains("<img") && !page.contains("onerror='"), "{page}");
    let table = csv(&log, &filter, &[]).unwrap();
    for start in ["=", "+", "-", "@", "\t", "\r", "\n", "\u{ff1d}"] {
        assert!(table.contains(&format!("'{start}cmd")), "{start:?}: {table}");
    }
}
