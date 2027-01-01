//! Sends one request (blocking; call it off the UI thread). Resolving a saved request into a
//! `ResolvedRequest` lives in `http_request_resolve`, the answer in `http_response_data`.

use crate::content_encoding::ACCEPTED;
use crate::cookie_session::CookieSession;
use crate::event_stream_log::{StreamWatch, is_event_stream, read_complete_events, read_stream};
use crate::host_certificates::HostCertificates;
use crate::http_client_cache::{CONNECT_TIMEOUT, client_for};
use crate::http_redirect_rules::{drop_body_headers, drop_foreign_headers, next_method, redirect_target, set_referer};
use crate::http_transfer::{CANCELLED, Limits, ResponseReader, body_of};
use crate::request_payload::RequestPayload;
use crate::request_settings::{ProxySetting, RequestSettings};
use crate::response_body_reader::read_response_body;
use anyhow::{Result, anyhow, bail};
use reqwest::header::{COOKIE, HeaderMap, HeaderName, HeaderValue, SET_COOKIE};
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub use crate::http_request_resolve::resolve_request;
pub use crate::http_response_data::{RedirectHop, ResponseData};

const MAX_RESPONSE_BYTES: u64 = 50 * 1024 * 1024;
/// Far enough away to never come, near enough for the clock to hold.
const LONGEST_STREAM: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const USER_AGENT: &str = concat!("ReqStudio/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug)]
pub struct ResolvedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<RequestPayload>,
    pub unresolved: Vec<String>,
    pub settings: RequestSettings,
}

impl ResolvedRequest {
    pub(crate) fn proxy_url(&self) -> Option<&str> {
        match &self.settings.proxy {
            ProxySetting::Url { url } => Some(url),
            _ => None,
        }
    }
}

/// Decides whether to follow a redirect `from` one URL `to` the next.
pub type FollowRedirect = Arc<dyn Fn(&reqwest::Url, &reqwest::Url) -> bool + Send + Sync>;

#[derive(Clone, Default)]
pub struct SendOptions {
    /// `None` follows every redirect. A refused one is returned as the response.
    pub follow_redirect: Option<FollowRedirect>,
    /// Setting it aborts the transfer.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Adds the cookies of each URL on the way and collects the ones that are set.
    pub(crate) cookies: Option<Arc<CookieSession>>,
    /// Client certificates and private authorities, looked up for each host on the way.
    pub certificates: HostCertificates,
    /// Shows a streamed answer while it runs. `None` waits for its end like for any other.
    pub stream: Option<StreamWatch>,
    /// Part of a collection run: an event stream is read until the time limit, then the answer is
    /// what has arrived.
    pub(crate) in_run: bool,
    /// Gets the connection of a `101 Switching Protocols` answer.
    pub(crate) upgrade: Option<UpgradeSlot>,
}

pub(crate) type UpgradeSlot = Arc<Mutex<Option<reqwest::Response>>>;

/// Headers the app adds when the request does not set them.
pub(crate) fn default_headers(req: &ResolvedRequest) -> Vec<(String, String)> {
    [("user-agent", USER_AGENT), ("accept", "*/*"), ("accept-encoding", ACCEPTED)]
        .into_iter()
        .filter(|(name, _)| !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// Follows redirects; `timeout` covers the whole exchange including the body.
pub fn send_request(req: &ResolvedRequest, timeout: Duration) -> Result<ResponseData> {
    send_request_with(req, timeout, &SendOptions::default())
}

fn header_map(req: &ResolvedRequest) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for (name, value) in req.headers.iter().chain(&default_headers(req)) {
        let header = HeaderName::from_bytes(name.as_bytes()).map_err(|_| anyhow!("invalid header name: {name:?}"))?;
        let value = HeaderValue::from_bytes(value.as_bytes()).map_err(|_| anyhow!("invalid value for header {name}"))?;
        headers.append(header, value);
    }
    Ok(headers)
}

fn readable(headers: &HeaderMap) -> Vec<(String, String)> {
    headers.iter().map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect()
}

/// The headers of one hop: the jar's cookies join a hand-written `Cookie`.
fn with_cookies(headers: &HeaderMap, url: &reqwest::Url, cookies: Option<&CookieSession>) -> HeaderMap {
    let mut headers = headers.clone();
    if let Some(cookies) = cookies {
        let own = headers.get(COOKIE).and_then(|v| v.to_str().ok()).map(String::from);
        if let Some(value) = cookies.header(url, own.as_deref()).and_then(|v| HeaderValue::from_bytes(v.as_bytes()).ok()) {
            headers.insert(COOKIE, value);
        }
    }
    headers
}

/// `send_request` with control over redirects, cookies and cancelling.
pub fn send_request_with(req: &ResolvedRequest, timeout: Duration, options: &SendOptions) -> Result<ResponseData> {
    let settings = &req.settings;
    let mut method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|_| anyhow!("invalid method: \"{}\"", req.method))?;
    let mut url = reqwest::Url::parse(&req.url).map_err(|e| anyhow!("invalid URL: {e}"))?;
    let mut headers = header_map(req)?;
    let mut body = req.body.as_ref();
    let cookies = options.cookies.as_deref();
    let mut redirects: Vec<RedirectHop> = Vec::new();
    let mut tls_unverified = false;
    let started = Instant::now();
    let limits = Limits { cancel: options.cancel.clone(), deadline: started + timeout, timeout };

    let response = loop {
        tls_unverified |= !settings.verify_tls && url.scheme() == "https";
        let client = client_for(settings, options.certificates.material_for(&url)?)?;
        let mut request = client.request(method.clone(), url.clone()).headers(with_cookies(&headers, &url, cookies));
        if let Some(body) = body {
            request = request.body(body_of(body)?);
        }
        let response = limits.run(request.send())?.map_err(|e| describe(&e.without_url()))?;
        if let Some(cookies) = cookies {
            cookies.received(&url, response.headers().get_all(SET_COOKIE).iter().map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()));
        }
        let Some(next) = redirect_target(response.status(), response.headers(), &url).filter(|_| settings.follow_redirects) else { break response };
        if options.follow_redirect.as_ref().is_some_and(|follow| !follow(&url, &next)) {
            break response;
        }
        if redirects.len() >= settings.max_redirects as usize {
            bail!("Request failed: too many redirects (over {})", settings.max_redirects);
        }
        redirects.push(RedirectHop { status: response.status().as_u16(), url: url.to_string() });
        let (next_method, keeps_body) = next_method(response.status(), &method);
        if !keeps_body {
            body = None;
            drop_body_headers(&mut headers);
        }
        drop_foreign_headers(&mut headers, &url, &next);
        // A guarded send must not leak its URL (which may hold a key) to the next hop.
        if options.follow_redirect.is_none() {
            set_referer(&mut headers, &url, &next);
        }
        (method, url) = (next_method, next);
    };

    let ttfb_ms = started.elapsed().as_millis() as u64;
    let status = response.status();
    let http_version = format!("{:?}", response.version());
    let raw_headers = response.headers().clone();
    let headers = readable(&raw_headers);
    let mut answer = ResponseData {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or_default().to_string(),
        header_bytes: headers.iter().map(|(k, v)| k.len() + v.len() + 4).sum(),
        headers,
        ttfb_ms,
        http_version,
        final_url: url.to_string(),
        redirects,
        tls_unverified,
        ..Default::default()
    };
    if let Some(slot) = options.upgrade.as_ref().filter(|_| status == reqwest::StatusCode::SWITCHING_PROTOCOLS) {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(response);
        answer.elapsed_ms = ttfb_ms;
        return Ok(answer);
    }
    if options.in_run && is_event_stream(&raw_headers) {
        let reader = ResponseReader { response, chunk: Default::default(), limits: limits.clone() };
        (answer.body, answer.stream_cut) = read_complete_events(&raw_headers, reader);
        // The user's stop is no answer.
        if options.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            bail!(CANCELLED);
        }
        answer.elapsed_ms = started.elapsed().as_millis() as u64;
        return Ok(answer);
    }
    if let Some(watch) = options.stream.as_ref().filter(|watch| watch.any_type || is_event_stream(&raw_headers)) {
        // The time limit was for getting here; from now on the user decides when it is over.
        let limits = Limits { deadline: Instant::now() + LONGEST_STREAM, ..limits };
        let reader = ResponseReader { response, chunk: Default::default(), limits };
        let (summary, totals) = read_stream(&raw_headers, reader, answer.status, watch);
        answer.body = summary.into_bytes();
        answer.stream = Some(totals);
        answer.elapsed_ms = started.elapsed().as_millis() as u64;
        return Ok(answer);
    }
    let reader = ResponseReader { response, chunk: Default::default(), limits: limits.clone() };
    let body = read_response_body(&raw_headers, reader, MAX_RESPONSE_BYTES).map_err(|e| match (limits.check(), e.downcast_ref::<reqwest::Error>()) {
        (Err(stopped), _) => stopped,
        (Ok(()), Some(inner)) => describe(inner),
        (Ok(()), None) => anyhow!("error while reading the response: {e:#}"),
    })?;
    Ok(ResponseData { body: body.head, file: body.file, wire_bytes: body.wire_bytes, elapsed_ms: started.elapsed().as_millis() as u64, ..answer })
}

/// A readable message with the underlying cause. `error` must already be stripped of its URL,
/// which may carry a key.
fn describe(error: &reqwest::Error) -> anyhow::Error {
    let mut cause: &dyn Error = error;
    while let Some(next) = cause.source() {
        cause = next;
    }
    if error.is_timeout() {
        return anyhow!("Timed out: couldn't connect within {} seconds", CONNECT_TIMEOUT.as_secs());
    }
    if error.is_connect() {
        let refused = cause.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused);
        let note = if refused { "the server refused the connection (connection refused): " } else { "" };
        return anyhow!("Couldn't connect: {note}{cause}");
    }
    anyhow!("Request failed: {error}: {cause}")
}
