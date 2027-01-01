//! How one request is sent: timeout, redirects, TLS, proxy, HTTP version, cookies. Saved with the
//! request only when something differs from the defaults, so older files stay as they are.

use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_REDIRECTS: u32 = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ProxySetting {
    /// Windows' proxy settings, or the `HTTP_PROXY` family of variables.
    #[default]
    System,
    None,
    /// `http://host:port`; may contain `{{variables}}`.
    Url {
        #[serde(default)]
        url: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HttpVersion {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "1.1")]
    Http11,
    #[serde(rename = "2")]
    Http2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestSettings {
    /// Whole exchange, body included. `None` (or 0) uses the caller's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u32>,
    pub follow_redirects: bool,
    pub max_redirects: u32,
    /// `false` accepts any certificate; the response then carries a warning.
    pub verify_tls: bool,
    pub proxy: ProxySetting,
    pub http_version: HttpVersion,
    /// `false` puts query parameters into the URL as typed (already encoded by hand).
    pub encode_url: bool,
    /// Send and store the cookies of the collection's environment.
    pub cookies: bool,
    /// Show the answer line by line while it arrives; `text/event-stream` always is. Only written
    /// when on, so approvals of schedules made before it existed stay valid.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stream: bool,
    /// The request opens a WebSocket (`websocket_request`), so its address may be `ws://` or
    /// `wss://`. Never read from or written to a file.
    #[serde(skip)]
    pub websocket: bool,
}

impl Default for RequestSettings {
    fn default() -> Self {
        Self {
            timeout_seconds: None,
            follow_redirects: true,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            verify_tls: true,
            proxy: ProxySetting::System,
            http_version: HttpVersion::Auto,
            encode_url: true,
            cookies: true,
            stream: false,
            websocket: false,
        }
    }
}

impl RequestSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
