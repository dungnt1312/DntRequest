//! What is kept and shown about one send, with every secret already replaced by `{{name}}`.

use crate::response_charset::Reading;
use crate::app_paths::now_ms;
use crate::caller_policy::Caller;
use crate::hook_output_for_agents::AgentHookNote;
use crate::hook_run_note::HookRunNote;
use crate::http_request_sender::ResponseData;
use crate::request_assertions::AssertionResult;
use crate::request_captures::CaptureResult;
use crate::response_credential_headers::redact_credentials;
use crate::response_value_reading::MetricReading;
use crate::secret_mask::SecretSet;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Cap for the stored request and response bodies.
pub const MAX_RECORD_BODY_BYTES: usize = 256 * 1024;
/// Cap for what an agent can read of an answer; more than this is not held in memory anyway.
const MAX_AGENT_BODY_BYTES: usize = crate::response_body_reader::SPILL_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SendResult {
    Sent,
    Blocked,
    Denied,
    Failed,
    /// Stopped by the user while it ran.
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskedSendRecord {
    pub at_unix_ms: u64,
    pub caller: Caller,
    pub collection: Option<String>,
    pub item_path: Option<String>,
    pub environment: Option<String>,
    pub method: String,
    pub url: String,
    pub host: String,
    pub request_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub request_bytes: usize,
    pub unresolved: Vec<String>,
    pub outcome: SendResult,
    /// Why it was blocked, denied or failed.
    pub error: Option<String>,
    pub status: Option<u16>,
    pub duration_ms: u64,
    pub response_bytes: usize,
    pub response_headers: Vec<(String, String)>,
    /// `None` when there is no response or it is not text.
    pub response_body: Option<String>,
    pub response_truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<CaptureResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<AssertionResult>,
    /// The collection run this send belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// `retried after refreshing token`: the first answer was dropped, this is the second one. `sent once, ...`: no
    /// second request went out, but the first one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retried: Option<String>,
    /// The hooks that ran, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<HookRunNote>,
    /// The hooks as the agent that sent this may see them; `hooks` is for the user.
    #[serde(skip)]
    pub hooks_for_agent: Vec<AgentHookNote>,
    /// The masked body when it is longer than `response_body`, and whether the answer goes on after it. For the agent
    /// that sent this, never for the log.
    #[serde(skip)]
    long_body: Option<(String, bool)>,
    /// Finds the log rows of the requests its hooks sent (`RequestLog::sent_by_hooks`); `None` = there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_id: Option<String>,
    /// Numbers for value panels, on their way to the log.
    #[serde(skip)]
    pub(crate) values: Vec<MetricReading>,
}

/// A response as an agent may see it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MaskedResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub truncated: bool,
    pub size_bytes: usize,
    pub elapsed_ms: u64,
}

impl SecretSet {
    /// `head_text` in a form in which `mask` sees every secret (`ResponseData::reading_for`).
    pub(crate) fn readable_text<'a>(&self, response: &'a ResponseData) -> Option<Cow<'a, str>> {
        match response.reading_for(self) {
            Reading::Declared => response.head_text(),
            Reading::AsUtf8 => response.head_as_utf8(),
            Reading::Nothing => None,
        }
    }

    /// Masks headers (also credentials the server made up) and body; the body is cut to `max_body_bytes`.
    pub fn mask_response(&self, response: &ResponseData, max_body_bytes: usize) -> MaskedResponse {
        let (body, truncated) = match self.readable_text(response) {
            Some(text) => {
                let (body, truncated) = self.mask_capped(&text, max_body_bytes);
                (Some(body), truncated || response.file.is_some())
            }
            None => (None, false),
        };
        MaskedResponse {
            status: response.status,
            status_text: response.status_text.clone(),
            headers: redact_credentials(&response.headers).iter().map(|(k, v)| (self.mask(k), self.mask(v))).collect(),
            body,
            truncated,
            size_bytes: response.body_len(),
            elapsed_ms: response.elapsed_ms,
        }
    }
}

impl MaskedSendRecord {
    pub(crate) fn new(caller: Caller, collection: Option<&str>, environment: Option<&str>) -> Self {
        Self {
            at_unix_ms: now_ms(),
            caller,
            collection: collection.map(String::from),
            item_path: None,
            environment: environment.map(String::from),
            method: String::new(),
            url: String::new(),
            host: String::new(),
            request_headers: Vec::new(),
            request_body: None,
            request_bytes: 0,
            unresolved: Vec::new(),
            outcome: SendResult::Failed,
            error: None,
            status: None,
            duration_ms: 0,
            response_bytes: 0,
            response_headers: Vec::new(),
            response_body: None,
            response_truncated: false,
            captures: Vec::new(),
            tests: Vec::new(),
            run_id: None,
            retried: None,
            hooks: Vec::new(),
            hooks_for_agent: Vec::new(),
            long_body: None,
            send_id: None,
            values: Vec::new(),
        }
    }

    pub(crate) fn answered(&mut self, response: &ResponseData, secrets: &SecretSet) {
        let masked = secrets.mask_response(response, MAX_RECORD_BODY_BYTES);
        self.outcome = SendResult::Sent;
        self.status = Some(masked.status);
        self.duration_ms = masked.elapsed_ms;
        self.response_bytes = masked.size_bytes;
        self.response_headers = masked.headers;
        self.response_body = masked.body;
        self.response_truncated = masked.truncated;
        let whole = (self.caller.is_agent() && masked.truncated).then(|| secrets.mask_response(response, MAX_AGENT_BODY_BYTES));
        self.long_body = whole.and_then(|whole| Some((whole.body?, whole.truncated)));
    }

    /// A value captured from the answer may also stand in what was sent.
    pub(crate) fn hide(&mut self, secrets: &SecretSet) {
        let mask = |text: &mut String| *text = secrets.mask(text);
        [&mut self.url, &mut self.host].into_iter().chain(&mut self.request_body).chain(&mut self.error).for_each(mask);
        self.request_headers.iter_mut().for_each(|(_, value)| mask(value));
    }

    /// Keeps the status, puts `note` in place of what the server said.
    pub(crate) fn withhold_response(&mut self, note: &str) {
        self.response_headers = Vec::new();
        self.response_body = Some(note.to_string());
        self.response_truncated = false;
        self.long_body = None;
    }

    /// As much of the masked body as an agent may read, and whether the answer goes on after it.
    pub(crate) fn body_for_agents(&self) -> Option<(&str, bool)> {
        let long = self.long_body.as_ref().map(|(body, cut)| (body.as_str(), *cut));
        long.or_else(|| Some((self.response_body.as_deref()?, self.response_truncated)))
    }

    /// The masked response for agents; `None` when nothing came back.
    pub fn response_view(&self) -> Option<MaskedResponse> {
        let status = self.status?;
        let status_text = reqwest::StatusCode::from_u16(status).ok().and_then(|s| s.canonical_reason()).unwrap_or_default();
        Some(MaskedResponse {
            status,
            status_text: status_text.to_string(),
            headers: self.response_headers.clone(),
            body: self.response_body.clone(),
            truncated: self.response_truncated,
            size_bytes: self.response_bytes,
            elapsed_ms: self.duration_ms,
        })
    }
}
