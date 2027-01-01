//! Turns the masked record of one send into a request log row.

use crate::hook_run_note::failure_of;
use crate::project_ref::ProjectKey;
use crate::request_log_record::{LOG_BODY_LIMIT, LogRecord};
use crate::send_gateway::SendContext;
use crate::send_record::{MaskedSendRecord, SendResult};
use crate::trusted_collection_store::CaptureMode;

pub(crate) fn log_record(record: &MaskedSendRecord, ctx: &SendContext, capture: CaptureMode) -> LogRecord {
    let outcome = match record.outcome {
        SendResult::Sent if record.status.is_some_and(|status| status >= 400) => "http_error",
        SendResult::Sent => "ok",
        SendResult::Failed => "network_error",
        SendResult::Blocked => "blocked",
        SendResult::Denied => "denied",
        SendResult::Cancelled => "cancelled",
    };
    let bodies = match capture {
        CaptureMode::Off => false,
        CaptureMode::Errors => outcome != "ok",
        CaptureMode::All => true,
    };
    let cut = record.response_truncated || record.request_bytes > LOG_BODY_LIMIT;
    LogRecord {
        at_ms: record.at_unix_ms,
        project: Some(ProjectKey::of(&ctx.workspace)),
        caller: record.caller.to_string(),
        caller_detail: ctx.caller_detail.clone(),
        collection: record.collection.clone(),
        item_path: record.item_path.clone(),
        environment: record.environment.clone(),
        method: record.method.clone(),
        url: record.url.clone(),
        host: record.host.clone(),
        status: record.status,
        outcome: outcome.to_string(),
        error: record.error.clone(),
        duration_ms: record.duration_ms,
        request_bytes: record.request_bytes as u64,
        response_bytes: record.response_bytes as u64,
        request_headers: record.request_headers.clone(),
        request_body: record.request_body.clone().filter(|_| bodies),
        response_headers: record.response_headers.clone(),
        response_body: record.response_body.clone().filter(|_| bodies),
        body_truncated: bodies && cut,
        run_id: record.run_id.clone(),
        tests: record.tests.clone(),
        captures: record.captures.clone(),
        retried: record.retried.clone(),
        hook_count: record.hooks.len() as u32,
        hook_error: failure_of(&record.hooks),
        send_id: record.send_id.clone(),
        parent_send_id: None,
        sent_by_hook: None,
        values: record.values.clone(),
    }
}
