//! "Copy as Markdown": request and response of one send for a ticket, built from the masked
//! record only.

use crate::response_credential_headers::redact_credentials;
use crate::send_record::MaskedSendRecord;

const MAX_SNIPPET_BODY_CHARS: usize = 4_000;

/// A code fence longer than any run of backticks inside.
fn fenced(language: &str, text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{}\n{fence}\n", text.trim_end())
}

fn block(headers: &[(String, String)], body: Option<&str>) -> String {
    let mut out = String::new();
    if !headers.is_empty() {
        let lines: Vec<String> = headers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        out.push_str(&fenced("http", &lines.join("\n")));
    }
    if let Some(body) = body.filter(|b| !b.is_empty()) {
        let pretty = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| serde_json::to_string_pretty(&v).ok());
        let language = if pretty.is_some() { "json" } else { "" };
        let text = pretty.unwrap_or_else(|| body.to_string());
        let cut = text.char_indices().nth(MAX_SNIPPET_BODY_CHARS).map(|(at, _)| at);
        out.push_str(&fenced(language, &text[..cut.unwrap_or(text.len())]));
        if cut.is_some() {
            out.push_str("_Body cut._\n");
        }
    }
    out
}

pub fn markdown_snippet(record: &MaskedSendRecord) -> String {
    let mut out = format!("### Request\n\n`{} {}`\n\n", record.method, record.url);
    out.push_str(&block(&record.request_headers, record.request_body.as_deref()));
    match record.status {
        Some(status) => out.push_str(&format!("\n### Response: {status} ({} ms, {} bytes)\n\n", record.duration_ms, record.response_bytes)),
        None => out.push_str(&format!("\n### No response: {}\n\n", record.error.as_deref().unwrap_or("not sent"))),
    }
    out.push_str(&block(&redact_credentials(&record.response_headers), record.response_body.as_deref()));
    out
}
