//! Which cookies a server may set and which requests get them back (RFC 6265: domain, path,
//! expiry, secure).

use crate::cookie_date::parse_cookie_date;
use crate::set_cookie_header::parse_set_cookie;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// More than browsers accept is not worth keeping.
const MAX_COOKIE_BYTES: usize = 4096;
const MAX_COOKIES: usize = 300;

/// Holds a value, so it deliberately has no `Debug`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StoredCookie {
    pub name: String,
    pub value: String,
    /// Lower case, without a leading dot.
    pub domain: String,
    /// Set without `Domain`: only this very host gets it.
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// `None` = no expiry given; kept until it is deleted.
    pub expires_ms: Option<u64>,
    /// Origin of the answer that set it. `None` = not known (kept by an older version), so it only goes where a secret may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_by: Option<String>,
}

fn is_ip(host: &str) -> bool {
    host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
}

/// `com`, `co.uk`, `com.vn`: shared by unrelated owners. Not the full public suffix list, only
/// its regular part.
fn is_shared_suffix(domain: &str) -> bool {
    match domain.split_once('.') {
        None => true,
        Some((second, top)) => top.len() == 2 && !top.contains('.') && matches!(second, "co" | "com" | "net" | "org" | "gov" | "edu" | "ac" | "mil" | "or" | "ne" | "go"),
    }
}

fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain || (!is_ip(host) && host.strip_suffix(domain).is_some_and(|sub| sub.ends_with('.')))
}

fn default_path(url: &Url) -> String {
    match url.path().rfind('/') {
        None | Some(0) => "/".into(),
        Some(at) => url.path()[..at].to_string(),
    }
}

fn path_matches(request: &str, cookie: &str) -> bool {
    request == cookie || request.strip_prefix(cookie).is_some_and(|rest| cookie.ends_with('/') || rest.starts_with('/'))
}

impl StoredCookie {
    /// The cookie `header` sets when `url` answers with it; `None` when it may not.
    pub fn from_header(header: &str, url: &Url, now_ms: u64) -> Option<Self> {
        let parsed = parse_set_cookie(header)?;
        // As sent: quotes belong to the value and go back with it.
        let value = header.split(';').next()?.split_once('=')?.1.trim().to_string();
        if parsed.name.len() + value.len() > MAX_COOKIE_BYTES || value.chars().chain(parsed.name.chars()).any(char::is_control) {
            return None;
        }
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        let wanted = parsed.domain.as_deref().map(|d| d.trim_start_matches('.').to_ascii_lowercase()).filter(|d| !d.is_empty());
        let (domain, host_only) = match wanted {
            Some(domain) if domain == host => (domain, is_ip(&host) || is_shared_suffix(&host)),
            Some(domain) if domain_matches(&host, &domain) && !is_shared_suffix(&domain) => (domain, false),
            Some(_) => return None,
            None => (host, true),
        };
        if parsed.secure && url.scheme() != "https" {
            return None;
        }
        let expires_ms = match parsed.max_age.as_deref().and_then(|age| age.trim().parse::<i64>().ok()) {
            Some(age) => Some(if age <= 0 { 0 } else { now_ms.saturating_add((age as u64).saturating_mul(1000)) }),
            None => parsed.expires.as_deref().and_then(parse_cookie_date),
        };
        Some(Self {
            path: parsed.path.filter(|p| p.starts_with('/')).unwrap_or_else(|| default_path(url)),
            name: parsed.name,
            value,
            domain,
            host_only,
            secure: parsed.secure,
            http_only: parsed.http_only,
            expires_ms,
            set_by: Some(url.origin().ascii_serialization()),
        })
    }

    /// Whether `url`, which gets it by `goes_to`, tells nobody new what it is: the server that set it, or another host of
    /// the domain that server named. A jar takes no notice of ports, but another port can be a program of somebody else,
    /// and without TLS everybody on the way reads it.
    pub fn returns_to(&self, url: &Url) -> bool {
        let Some(set_by) = self.set_by.as_deref().and_then(|origin| Url::parse(origin).ok()) else { return false };
        let same_port = set_by.port_or_known_default() == url.port_or_known_default() || (set_by.port().is_none() && url.port().is_none());
        same_port && !(set_by.scheme() == "https" && url.scheme() == "http")
    }

    pub fn expired(&self, now_ms: u64) -> bool {
        self.expires_ms.is_some_and(|at| at <= now_ms)
    }

    pub fn goes_to(&self, url: &Url, now_ms: u64) -> bool {
        let Some(host) = url.host_str().map(|h| h.trim_end_matches('.').to_ascii_lowercase()) else { return false };
        let host_ok = if self.host_only { host == self.domain } else { domain_matches(&host, &self.domain) };
        host_ok && path_matches(url.path(), &self.path) && (!self.secure || url.scheme() == "https") && !self.expired(now_ms)
    }

    pub fn same_slot(&self, other: &Self) -> bool {
        self.name == other.name && self.domain == other.domain && self.path == other.path
    }
}

/// Puts `cookie` into `jar`, replacing the one in its place; an expired one only removes it.
pub(crate) fn accept(jar: &mut Vec<StoredCookie>, cookie: StoredCookie, now_ms: u64) {
    jar.retain(|known| !known.same_slot(&cookie) && !known.expired(now_ms));
    if !cookie.expired(now_ms) {
        jar.push(cookie);
        if jar.len() > MAX_COOKIES {
            jar.remove(0);
        }
    }
}
