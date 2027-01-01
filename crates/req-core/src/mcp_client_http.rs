//! MCP Streamable HTTP: every message is a POST; the answer is a JSON body or an SSE stream.

use crate::mcp_client::McpChannel;
use crate::mcp_jsonrpc::{notification, request, response_for};
use anyhow::{Result, anyhow, bail};
use reqwest::blocking::{Client, Response};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

const SESSION_HEADER: &str = "mcp-session-id";
const VERSION_HEADER: &str = "mcp-protocol-version";
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) struct HttpChannel {
    client: Client,
    url: reqwest::Url,
    headers: HeaderMap,
    next_id: u64,
}

impl HttpChannel {
    pub(crate) fn open(url: &str, custom: &BTreeMap<String, String>, connect_timeout: Duration) -> Result<Self> {
        let url = reqwest::Url::parse(url.trim()).map_err(|e| anyhow!("invalid MCP URL: {e}"))?;
        let mut headers = HeaderMap::new();
        for (name, value) in custom {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| anyhow!("invalid header name: {name:?}"))?;
            let value = HeaderValue::from_str(value).map_err(|_| anyhow!("invalid value for header {name}"))?;
            headers.insert(name, value);
        }
        headers.insert(ACCEPT, HeaderValue::from_static("application/json, text/event-stream"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        // Custom headers may carry keys: redirects are followed only within the same origin.
        let same_origin = reqwest::redirect::Policy::custom(|attempt| match attempt.previous().first() {
            Some(first) if first.origin() == attempt.url().origin() && attempt.previous().len() < 5 => attempt.follow(),
            _ => attempt.stop(),
        });
        let client = Client::builder()
            .use_rustls_tls()
            .connect_timeout(connect_timeout)
            .redirect(same_origin)
            .build()
            .map_err(|e| anyhow!("couldn't create the HTTP client: {e}"))?;
        Ok(Self { client, url, headers, next_id: 1 })
    }

    fn post(&mut self, message: &Value, timeout: Duration) -> Result<Response> {
        let response = self
            .client
            .post(self.url.clone())
            .headers(self.headers.clone())
            .timeout(timeout)
            .body(message.to_string())
            .send()
            // The URL is stripped: it may carry a key.
            .map_err(|e| anyhow!("couldn't call the MCP server: {:#}", anyhow::Error::from(e.without_url())))?;
        if let Some(session) = response.headers().get(SESSION_HEADER) {
            self.headers.insert(SESSION_HEADER, session.clone());
        }
        let status = response.status();
        if !status.is_success() {
            let mut body = String::new();
            // The snippet only decorates the error; a body that cannot be read is left out.
            let _ = response.take(300).read_to_string(&mut body);
            bail!("MCP server returned HTTP {status}: {}", body.trim());
        }
        Ok(response)
    }
}

/// Reads events until the one answering `id`; the server may keep the stream open after it.
fn read_sse(response: impl Read, id: u64) -> Result<Value> {
    let mut data = String::new();
    let mut lines = BufReader::new(response.take(MAX_RESPONSE_BYTES)).lines();
    loop {
        let line = lines.next().transpose().map_err(|e| anyhow!("error reading SSE from the MCP server: {e}"))?;
        match line.as_deref() {
            // A blank line (or the end of the stream) closes an event.
            Some("") | None => {
                if let Ok(message) = serde_json::from_str::<Value>(&data)
                    && let Some(result) = response_for(&message, id)
                {
                    return result;
                }
                data.clear();
                if line.is_none() {
                    bail!("the MCP server closed the stream without replying");
                }
            }
            Some(text) => {
                if let Some(part) = text.strip_prefix("data:") {
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(part.strip_prefix(' ').unwrap_or(part));
                }
            }
        }
    }
}

impl McpChannel for HttpChannel {
    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let response = self.post(&request(id, method, params), timeout)?;
        let sse = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));
        if sse {
            return read_sse(response, id);
        }
        let mut body = Vec::new();
        response.take(MAX_RESPONSE_BYTES).read_to_end(&mut body).map_err(|e| anyhow!("error reading the MCP response: {e}"))?;
        let message: Value = serde_json::from_slice(&body).map_err(|_| anyhow!("the MCP server returned non-JSON data"))?;
        response_for(&message, id).ok_or_else(|| anyhow!("the MCP response doesn't match the request id"))?
    }

    fn notify(&mut self, method: &str, timeout: Duration) -> Result<()> {
        self.post(&notification(method), timeout).map(drop)
    }

    fn set_protocol_version(&mut self, version: &str) {
        if let Ok(value) = HeaderValue::from_str(version) {
            self.headers.insert(VERSION_HEADER, value);
        }
    }
}
