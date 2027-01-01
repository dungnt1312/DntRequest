//! Line diff of two texts.

use req_core::text_diff::{DiffKind, DiffStats, diff_lines, diff_stats};
use std::time::{Duration, Instant};

/// `" a"`, `"-b"`, `"+c"`.
fn marked(old: &str, new: &str) -> Vec<String> {
    diff_lines(old, new)
        .into_iter()
        .map(|line| {
            let mark = match line.kind {
                DiffKind::Same => ' ',
                DiffKind::Added => '+',
                DiffKind::Removed => '-',
            };
            format!("{mark}{}", line.text)
        })
        .collect()
}

#[test]
fn equal_and_empty_inputs() {
    assert_eq!(marked("a\nb", "a\nb"), [" a", " b"]);
    assert!(diff_lines("", "").is_empty());
    assert_eq!(marked("", "a"), ["+a"]);
    assert_eq!(marked("a", ""), ["-a"]);
}

#[test]
fn fully_different_lists_removed_first() {
    assert_eq!(marked("a\nb", "c\nd"), ["-a", "-b", "+c", "+d"]);
}

#[test]
fn insert_and_change_in_the_middle() {
    assert_eq!(marked("a\nb\nc", "a\nb\nnew\nc"), [" a", " b", "+new", " c"]);
    assert_eq!(marked("1\n2\n3\n4\n5", "0\n1\n3\nx\n5"), ["+0", " 1", "-2", " 3", "-4", "+x", " 5"]);
    assert_eq!(diff_stats(&diff_lines("a\nb\nc", "a\nB\nc")), DiffStats { same: 2, added: 1, removed: 1 });
}

#[test]
fn crlf_equals_lf() {
    assert_eq!(marked("a\r\nb\r\n", "a\nb"), [" a", " b"]);
}

#[test]
fn large_input_falls_back_to_prefix_and_suffix() {
    let old: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 100\n", "changed\n").replace("line 19000\n", "changed too\n");
    let started = Instant::now();
    let stats = diff_stats(&diff_lines(&old, &new));
    assert!(started.elapsed() < Duration::from_secs(5));
    // Everything between the two changes is replaced as one block.
    assert_eq!(stats, DiffStats { same: 100 + 999, added: 18_901, removed: 18_901 });
}

#[test]
fn largest_exact_diff_finishes() {
    let old: String = (0..5_000).map(|i| format!("a{i}\n")).collect();
    let new: String = (0..5_000).map(|i| format!("b{i}\n")).collect();
    let started = Instant::now();
    assert_eq!(diff_stats(&diff_lines(&old, &new)), DiffStats { same: 0, added: 5_000, removed: 5_000 });
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
}

#[test]
fn logged_responses_diff_status_headers_and_body() {
    use req_core::request_log_query::{LogDetail, LogRow};
    use req_core::response_history_diff::diff_responses;
    let detail = |status, body: &str| LogDetail {
        row: LogRow {
            id: 1, at_ms: 0, caller: "user".into(), caller_detail: None, collection: None, item_path: None, environment: None,
            method: "GET".into(), url: String::new(), host: String::new(), status: Some(status), outcome: "ok".into(), error: None,
            duration_ms: 0, request_bytes: 0, response_bytes: 0, body_truncated: false, ..Default::default()
        },
        request_headers: Vec::new(),
        request_body: None,
        response_headers: vec![("Content-Type".into(), "application/json".into())],
        response_body: Some(body.into()), ..Default::default()
    };
    let diff = diff_responses(&detail(200, r#"{"a":1,"b":2}"#), &detail(500, r#"{"a":1,"b":3}"#));
    let changed: Vec<_> = diff.iter().filter(|l| l.kind != DiffKind::Same).map(|l| (l.kind, l.text.as_str())).collect();
    assert_eq!(changed, [(DiffKind::Removed, "HTTP 200"), (DiffKind::Added, "HTTP 500"), (DiffKind::Removed, "  \"b\": 2"), (DiffKind::Added, "  \"b\": 3")]);
}
