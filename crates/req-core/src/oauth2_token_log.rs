//! The request log's row of one token request: who asked, which server, what it answered. Nothing the
//! request or the answer held is written, not even how long it was.

use crate::app_paths::now_ms;
use crate::http_request_sender::ResponseData;
use crate::http_transfer::is_cancelled;
use crate::oauth2_flow::OAuthScope;
use crate::project_ref::ProjectKey;
use crate::request_log_record::LogRecord;
use anyhow::Result;
use reqwest::Url;

/// Stands where the log names a conversation or an MCP client.
pub const TOKEN_REQUEST: &str = "OAuth 2 token request";

/// The error of `result` is masked already.
pub(crate) fn log_token_request(scope: &OAuthScope, url: &str, result: &Result<ResponseData>) {
    let Some(log) = &scope.log else { return };
    let url = Url::parse(url).ok();
    let (status, duration_ms) = result.as_ref().map_or((None, 0), |response| (Some(response.status), response.elapsed_ms));
    log.append(LogRecord {
        at_ms: now_ms().saturating_sub(duration_ms),
        project: Some(ProjectKey::of(&scope.workspace)),
        caller: scope.caller.to_string(),
        caller_detail: Some(TOKEN_REQUEST.into()),
        collection: Some(scope.collection.clone()),
        environment: Some(scope.environment.clone()),
        method: "POST".into(),
        // Path and query may name a tenant or hold a key.
        url: url.as_ref().map(|url| url.origin().ascii_serialization()).unwrap_or_default(),
        host: url.as_ref().and_then(Url::host_str).unwrap_or_default().to_string(),
        status,
        outcome: match status {
            None if result.as_ref().is_err_and(is_cancelled) => "cancelled",
            None => "network_error",
            Some(400..) => "http_error",
            Some(_) => "ok",
        }
        .into(),
        error: result.as_ref().err().map(|error| format!("{error:#}")),
        duration_ms,
        run_id: scope.run_id.clone(),
        ..Default::default()
    });
}
