//! A saved WebSocket connection, `<name>.ws.json` beside the requests, and its handshake: an
//! ordinary GET that asks for an upgrade, so that everything that holds for a send holds for it.

use crate::app_paths::write_file_atomic;
use crate::item_path::ItemPath;
use crate::request_model::{AuthConfig, KeyValue, RequestDoc};
use crate::request_settings::{HttpVersion, RequestSettings};
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, ensure};
use base64::Engine;
use serde::{Deserialize, Serialize};

pub(crate) const WEBSOCKET_SUFFIX: &str = ".ws.json";
/// What the tree and the log show in place of an HTTP method.
pub const WEBSOCKET_METHOD: &str = "WS";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSocketDoc {
    /// `ws://` or `wss://`; may contain `{{variables}}`, or start with `/` like a request's.
    pub url: String,
    pub params: Vec<KeyValue>,
    pub headers: Vec<KeyValue>,
    pub auth: AuthConfig,
    /// Offered to the server, separated by commas.
    pub subprotocols: String,
    /// The message typed last.
    pub message: String,
}

impl Default for WebSocketDoc {
    fn default() -> Self {
        Self { url: String::new(), params: Vec::new(), headers: Vec::new(), auth: AuthConfig::Inherit, subprotocols: String::new(), message: String::new() }
    }
}

impl WebSocketDoc {
    /// The handshake, and the key the server has to answer for.
    pub(crate) fn handshake(&self) -> Result<(RequestDoc, String)> {
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("cannot create the WebSocket key: {e}"))?;
        let key = base64::engine::general_purpose::STANDARD.encode(bytes);
        let mut headers = self.headers.clone();
        headers.retain(|h| !["connection", "upgrade", "sec-websocket-key", "sec-websocket-version"].contains(&h.key.trim().to_ascii_lowercase().as_str()));
        headers.extend([("Connection", "Upgrade"), ("Upgrade", "websocket"), ("Sec-WebSocket-Version", "13"), ("Sec-WebSocket-Key", key.as_str())].map(|(name, value)| KeyValue::new(name, value)));
        if !self.subprotocols.trim().is_empty() {
            headers.push(KeyValue::new("Sec-WebSocket-Protocol", self.subprotocols.trim()));
        }
        // HTTP/2 has no upgrade, and a browser does not follow redirects here either.
        let settings = RequestSettings { websocket: true, http_version: HttpVersion::Http11, follow_redirects: false, ..Default::default() };
        Ok((RequestDoc { url: self.url.clone(), params: self.params.clone(), headers, auth: self.auth.clone(), settings, ..Default::default() }, key))
    }
}

impl Workspace {
    pub(crate) fn websocket_file(&self, path: &ItemPath) -> Result<std::path::PathBuf> {
        let mut file = self.folder(path)?.into_os_string();
        file.push(WEBSOCKET_SUFFIX);
        Ok(file.into())
    }

    pub fn is_websocket(&self, path: &ItemPath) -> bool {
        self.websocket_file(path).is_ok_and(|file| file.is_file()) && !self.request_file(path).is_ok_and(|file| file.is_file())
    }

    pub fn read_websocket(&self, path: &ItemPath) -> Result<WebSocketDoc> {
        let context = || format!("couldn't read the WebSocket {path}");
        let text = std::fs::read_to_string(self.websocket_file(path)?).with_context(context)?;
        serde_json::from_str(text.trim_start_matches('\u{feff}')).with_context(context)
    }

    pub fn write_websocket(&self, path: &ItemPath, doc: &WebSocketDoc) -> Result<()> {
        ensure!(!self.request_file(path)?.is_file(), "there is a request at {path}");
        let file = self.websocket_file(path)?;
        let context = || format!("couldn't write the WebSocket {path}");
        let new = self.first_new_part(path);
        file.parent().map_or(Ok(()), std::fs::create_dir_all).with_context(context)?;
        write_file_atomic(&file, serde_json::to_string_pretty(doc)?.as_bytes()).with_context(context)?;
        self.place_last(new);
        bump_change_counter();
        Ok(())
    }
}
