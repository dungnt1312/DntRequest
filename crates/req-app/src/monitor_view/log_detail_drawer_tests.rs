//! Tests of the log drawer: what "Copy as cURL" puts on the clipboard.

use super::curl_of;
use req_core::request_log_query::{LogDetail, LogRow};

#[test]
fn curl_keeps_the_logged_names_instead_of_values() {
    let row = LogRow {
        id: 1,
        project: None,
        at_ms: 0,
        caller: "user".into(),
        caller_detail: None,
        collection: None,
        item_path: None,
        environment: None,
        method: "POST".into(),
        url: "https://api.test/a?k={{token}}".into(),
        host: "api.test".into(),
        status: None,
        outcome: "ok".into(),
        error: None,
        duration_ms: 0,
        request_bytes: 3,
        response_bytes: 0,
        body_truncated: false,
        ..Default::default()
    };
    let headers = vec![("Authorization".to_string(), "Bearer {{token}}".to_string())];
    let detail = LogDetail { row, request_headers: headers, request_body: Some("a=1".into()), response_headers: Vec::new(), response_body: None, ..Default::default() };
    let curl = curl_of(&detail).unwrap();
    for part in ["-X POST", "k={{token}}", "Bearer {{token}}", "a=1"] {
        assert!(curl.contains(part), "{part} is not in {curl}");
    }
}
