//! What a redirect changes about a request, as browsers and curl do it.

use reqwest::header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, HeaderMap, HeaderValue, LOCATION, PROXY_AUTHORIZATION, REFERER, TRANSFER_ENCODING};
use reqwest::{Method, StatusCode, Url};

/// Where the answer points; `None` when it is not a redirect that can be followed.
pub(crate) fn redirect_target(status: StatusCode, headers: &HeaderMap, from: &Url) -> Option<Url> {
    if !matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = headers.get(LOCATION)?;
    let next = from.join(std::str::from_utf8(location.as_bytes()).ok()?).ok()?;
    matches!(next.scheme(), "http" | "https").then_some(next)
}

/// The method of the next request; the flag says whether the body is still sent.
pub(crate) fn next_method(status: StatusCode, method: &Method) -> (Method, bool) {
    match status.as_u16() {
        303 if *method != Method::HEAD => (Method::GET, false),
        301 | 302 if *method == Method::POST => (Method::GET, false),
        _ => (method.clone(), true),
    }
}

pub(crate) fn drop_body_headers(headers: &mut HeaderMap) {
    for name in [CONTENT_TYPE, CONTENT_LENGTH, CONTENT_ENCODING, TRANSFER_ENCODING] {
        headers.remove(name);
    }
}

/// Credentials and a hand-written `Host` belong to the first server only.
pub(crate) fn drop_foreign_headers(headers: &mut HeaderMap, from: &Url, to: &Url) {
    let same = from.host_str() == to.host_str() && from.port_or_known_default() == to.port_or_known_default();
    if !same {
        for name in [AUTHORIZATION, COOKIE, PROXY_AUTHORIZATION, HOST] {
            headers.remove(name);
        }
    }
}

/// The page the redirect came from, without credentials; nothing when TLS is left behind.
pub(crate) fn set_referer(headers: &mut HeaderMap, from: &Url, to: &Url) {
    if from.scheme() == "https" && to.scheme() == "http" {
        return;
    }
    let mut page = from.clone();
    let _ = page.set_username("");
    let _ = page.set_password(None);
    page.set_fragment(None);
    if let Ok(value) = HeaderValue::from_str(page.as_str()) {
        headers.insert(REFERER, value);
    }
}
