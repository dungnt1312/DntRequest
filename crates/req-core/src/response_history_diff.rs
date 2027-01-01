//! Two logged responses of one request as a line diff: status, headers, then the body. Log rows
//! are already masked.

use crate::request_log_query::LogDetail;
use crate::text_diff::{DiffLine, diff_lines};

/// The response of a log row as comparable text: JSON bodies are indented.
pub fn comparable_response(detail: &LogDetail) -> String {
    let mut out = match detail.row.status {
        Some(status) => format!("HTTP {status}\n"),
        None => format!("No response ({})\n", detail.row.outcome),
    };
    let mut headers: Vec<String> = detail.response_headers.iter().map(|(k, v)| format!("{}: {v}", k.to_ascii_lowercase())).collect();
    headers.sort();
    for header in headers {
        out.push_str(&header);
        out.push('\n');
    }
    out.push('\n');
    match &detail.response_body {
        Some(body) => match serde_json::from_str::<serde_json::Value>(body) {
            Ok(json) => out.push_str(&serde_json::to_string_pretty(&json).unwrap_or_else(|_| body.clone())),
            Err(_) => out.push_str(body),
        },
        None => out.push_str("(body not stored)"),
    }
    out
}

pub fn diff_responses(old: &LogDetail, new: &LogDetail) -> Vec<DiffLine> {
    diff_lines(&comparable_response(old), &comparable_response(new))
}
