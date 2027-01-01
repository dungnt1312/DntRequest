//! What the request log stores for one request. The caller masks secrets before building it;
//! the log writes exactly what it is given, apart from capping the bodies.

use crate::agent_call_trail::SentRows;
use crate::project_ref::ProjectKey;
use crate::request_assertions::AssertionResult;
use crate::request_captures::CaptureResult;
use crate::response_value_reading::MetricReading;
use crate::secret_mask::SecretSet;
use serde::{Deserialize, Serialize};

/// Longest request or response body kept, in bytes.
pub const LOG_BODY_LIMIT: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LogRecord {
    pub at_ms: u64,
    /// `None` = nobody knows which.
    #[serde(default)]
    pub project: Option<ProjectKey>,
    /// `user` | `chat` | `mcp` | `schedule`.
    pub caller: String,
    /// Chat conversation title or MCP client name.
    pub caller_detail: Option<String>,
    pub collection: Option<String>,
    pub item_path: Option<String>,
    pub environment: Option<String>,
    pub method: String,
    /// Already masked.
    pub url: String,
    pub host: String,
    pub status: Option<u16>,
    /// `ok` | `http_error` | `network_error` | `blocked` | `denied` | `cancelled`.
    pub outcome: String,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub request_bytes: u64,
    pub response_bytes: u64,
    pub request_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub response_headers: Vec<(String, String)>,
    pub response_body: Option<String>,
    /// Set by the store when it cut a body; a caller that already cut one may set it too.
    pub body_truncated: bool,
    /// The collection run the send belongs to.
    #[serde(default)]
    pub run_id: Option<String>,
    /// Assertion results, masked.
    #[serde(default)]
    pub tests: Vec<AssertionResult>,
    #[serde(default)]
    pub captures: Vec<CaptureResult>,
    /// What was done before the request was sent a second time; only that answer is here.
    #[serde(default)]
    pub retried: Option<String>,
    /// How many hooks ran around the send.
    #[serde(default)]
    pub hook_count: u32,
    /// Which one failed and why, masked. The request may have been answered all the same.
    #[serde(default)]
    pub hook_error: Option<String>,
    /// Set when hooks of this send sent requests of their own; those have it as `parent_send_id`.
    #[serde(default)]
    pub send_id: Option<String>,
    #[serde(default)]
    pub parent_send_id: Option<String>,
    /// `collection before of shop/orders`: the hook that sent this request.
    #[serde(default)]
    pub sent_by_hook: Option<String>,
    /// Numbers for value panels; they go into a table of their own.
    #[serde(skip)]
    pub values: Vec<MetricReading>,
}

/// A record on its way to the log, and who wants to know the row it gets.
pub(crate) struct Queued {
    pub record: LogRecord,
    pub sent: Option<SentRows>,
}

impl LogRecord {
    /// Cuts both bodies to [`LOG_BODY_LIMIT`] on a char boundary and flags the record.
    pub(crate) fn cap_bodies(&mut self) {
        for body in [&mut self.request_body, &mut self.response_body].into_iter().flatten() {
            if body.len() > LOG_BODY_LIMIT {
                let mut end = LOG_BODY_LIMIT;
                while !body.is_char_boundary(end) {
                    end -= 1;
                }
                body.truncate(end);
                body.shrink_to_fit();
                self.body_truncated = true;
            }
        }
    }

    /// Something in it turned out to be a secret after it was made.
    pub(crate) fn hide(&mut self, secrets: &SecretSet) {
        let mask = |text: &mut String| *text = secrets.mask(text);
        [&mut self.url, &mut self.host].into_iter().chain(&mut self.error).chain(&mut self.request_body).chain(&mut self.response_body).for_each(mask);
        self.request_headers.iter_mut().chain(&mut self.response_headers).for_each(|(_, value)| mask(value));
        for test in &mut self.tests {
            [&mut test.name, &mut test.expected].into_iter().chain(&mut test.actual).chain(&mut test.error).for_each(mask);
        }
        self.captures.iter_mut().flat_map(|capture| capture.error.iter_mut().chain(&mut capture.warning)).for_each(mask);
    }

    /// Rough memory held by the record, used to bound the writer's queue.
    pub(crate) fn approximate_bytes(&self) -> usize {
        let headers = self.request_headers.iter().chain(&self.response_headers);
        let header_bytes: usize = headers.map(|(k, v)| k.len() + v.len() + 48).sum();
        let body_bytes = self.request_body.as_ref().map_or(0, String::len) + self.response_body.as_ref().map_or(0, String::len);
        256 + self.url.len() + self.error.as_ref().map_or(0, String::len) + header_bytes + body_bytes
    }
}
