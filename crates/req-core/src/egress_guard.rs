//! A request that carries a secret may only go to a host the collection trusts. Checked before
//! any byte is sent, and again for every redirect.

use crate::http_request_sender::ResolvedRequest;
use crate::secret_mask::SecretSet;
use crate::url_query_codec::decode_component;
use base64::Engine;
use reqwest::Url;
use std::fmt;
use std::net::{IpAddr, Ipv6Addr};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub secret: String,
    pub allowed_hosts: Vec<String>,
}

impl Blocked {
    pub(crate) fn hosts_text(&self) -> String {
        match self.allowed_hosts.as_slice() {
            [] => "allowed hosts, and no host is allowed yet".to_string(),
            hosts => hosts.join(", "),
        }
    }
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Blocked: secret \"{}\" may only be sent to {}", self.secret, self.hosts_text())
    }
}

impl std::error::Error for Blocked {}

/// `host`, `host:port`, `[v6]`, `[v6]:port` or a bare v6 address. `None` for a bad port.
fn split_host_port(text: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = text.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = match tail {
            "" => None,
            _ => Some(tail.strip_prefix(':')?.parse().ok()?),
        };
        return Some((host, port));
    }
    match text.split_once(':') {
        // More than one colon: a bare IPv6 address.
        Some((_, port)) if port.contains(':') => Some((text, None)),
        Some((host, port)) => Some((host, Some(port.parse().ok()?))),
        None => Some((text, None)),
    }
}

/// The spelling the URL parser would give, so `API.Example.com.` equals `api.example.com`.
fn normal_host(host: &str) -> Option<String> {
    if host.contains(['/', '\\', '@', '?', '#', '[', ']']) {
        return None;
    }
    if host.contains(':') {
        return host.parse::<Ipv6Addr>().ok().map(|ip| ip.to_string());
    }
    let url = Url::parse(&format!("http://{host}/")).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_string())
}

/// In front of an entry: the host may also be reached without TLS.
const CLEAR_TEXT: &str = "http://";

/// Where something would go, as the parsed URL says.
struct Destination {
    host: String,
    port: u16,
    default_port: u16,
    /// Readable on the way: no TLS, and not a server on this computer.
    exposed: bool,
}

impl Destination {
    /// `None` for a host nobody can name. IPv6 with or without brackets.
    fn new(scheme: &str, host: &str, port: Option<u16>) -> Option<Self> {
        let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        let host = normal_host(bare)?;
        let clear = matches!(scheme, "http" | "ws");
        let local = host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        let default_port = if clear { 80 } else { 443 };
        Some(Self { host, port: port.unwrap_or(default_port), default_port, exposed: clear && !local })
    }

    fn matches(&self, pattern: &str) -> bool {
        let pattern = pattern.trim();
        let (clear_allowed, pattern) = pattern.strip_prefix(CLEAR_TEXT).map_or((false, pattern), |rest| (true, rest));
        let Some((wanted, wanted_port)) = split_host_port(pattern) else { return false };
        if wanted_port.unwrap_or(self.default_port) != self.port || (self.exposed && !clear_allowed) {
            return false;
        }
        match wanted.strip_prefix("*.") {
            Some(suffix) => normal_host(suffix).is_some_and(|suffix| self.host.strip_suffix(&suffix).is_some_and(|sub| sub.len() > 1 && sub.ends_with('.'))),
            None => normal_host(wanted).is_some_and(|wanted| wanted == self.host),
        }
    }

    fn allowed(&self, patterns: &[String]) -> bool {
        patterns.iter().any(|pattern| self.matches(pattern))
    }
}

/// Whether something may be sent to `host` as a URL of `scheme` gives it. An entry without a port
/// stands for the scheme's own port, one without `http://` for TLS (or a server on this computer).
pub fn host_allowed(scheme: &str, host: &str, port: Option<u16>, patterns: &[String]) -> bool {
    Destination::new(scheme, host, port).is_some_and(|to| to.allowed(patterns))
}

/// Whether `pattern` is something `host_allowed` can ever match: a host or `*.suffix`, each with
/// an optional `:port` behind and `http://` in front.
pub fn is_host_pattern(pattern: &str) -> bool {
    let pattern = pattern.trim();
    let pattern = pattern.strip_prefix(CLEAR_TEXT).unwrap_or(pattern);
    if pattern.contains(|c: char| c.is_whitespace() || "/\\@?#%{}".contains(c)) {
        return false;
    }
    let Some((host, port)) = split_host_port(pattern) else { return false };
    let host = match host.strip_prefix("*.") {
        Some(suffix) if !suffix.contains(':') => suffix,
        Some(_) => return false,
        None => host,
    };
    port != Some(0) && !host.contains('*') && normal_host(host).is_some()
}

/// Whether the entry stands for one host and port, not for all below a name.
pub fn is_exact_host(pattern: &str) -> bool {
    is_host_pattern(pattern) && !pattern.contains('*')
}

/// The pattern that would allow exactly where `url` points. `None` when the host is not spelled out,
/// e.g. it is a `{{variable}}`.
pub fn pattern_for_url(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    let clear = if Destination::new(url.scheme(), host, url.port())?.exposed { CLEAR_TEXT } else { "" };
    let port = url.port().map(|port| format!(":{port}")).unwrap_or_default();
    let pattern = format!("{clear}{host}{port}");
    is_host_pattern(&pattern).then_some(pattern)
}

/// An entry of the allowed hosts for somebody to read.
pub(crate) struct WrittenOut {
    /// With scheme and port. A server on this computer may be reached with and without TLS.
    pub address: String,
    pub host_and_port: String,
    pub without_tls: bool,
}

/// `None` for an entry that is none, or stands for many hosts.
pub(crate) fn written_out(pattern: &str) -> Option<WrittenOut> {
    let (without_tls, rest) = pattern.strip_prefix(CLEAR_TEXT).map_or((false, pattern), |rest| (true, rest));
    let (host, port) = split_host_port(rest).filter(|_| is_host_pattern(pattern) && !pattern.contains('*'))?;
    let local = !Destination::new("http", host, port)?.exposed;
    let (scheme, default_port) = match (without_tls, local) {
        (true, _) => ("http", Some(80)),
        (false, true) => ("http(s)", None),
        (false, false) => ("https", Some(443)),
    };
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    let host_and_port = port.or(default_port).map_or_else(|| host.clone(), |port| format!("{host}:{port}"));
    Some(WrittenOut { address: format!("{scheme}://{host_and_port}"), host_and_port, without_tls })
}

/// Whether the allowed hosts let through what the entry `pattern` would.
pub(crate) fn is_pattern_covered(pattern: &str, patterns: &[String]) -> bool {
    if patterns.iter().any(|known| known.trim().eq_ignore_ascii_case(pattern)) {
        return true;
    }
    let (scheme, address) = pattern.strip_prefix(CLEAR_TEXT).map_or(("https", pattern), |rest| ("http", rest));
    split_host_port(address).is_some_and(|(host, port)| host_allowed(scheme, host, port, patterns))
}

pub(crate) fn url_allowed(url: &Url, patterns: &[String]) -> bool {
    url.host_str().is_some_and(|host| host_allowed(url.scheme(), host, url.port(), patterns))
}

pub(crate) fn basic_pair(value: &str) -> Option<String> {
    let (scheme, encoded) = value.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded.trim()).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Name of a secret found anywhere in what would go on the wire.
pub(crate) fn secret_in<'a>(request: &ResolvedRequest, secrets: &'a SecretSet) -> Option<&'a str> {
    secrets
        .find(&request.url)
        .or_else(|| decode_component(&request.url).and_then(|url| secrets.find(&url)))
        .or_else(|| secrets.find(&request.method))
        .or_else(|| {
            request.headers.iter().find_map(|(name, value)| {
                secrets.find(name).or_else(|| secrets.find(value)).or_else(|| basic_pair(value).and_then(|pair| secrets.find(&pair)))
            })
        })
        .or_else(|| request.body.as_ref().and_then(|body| body.find_secret(secrets)))
        .or_else(|| request.proxy_url().and_then(|proxy| secrets.find(proxy)))
}

/// A proxy named by the request must be trusted; the system's own is the user's choice. Nearly every
/// proxy is spoken to without TLS, so that alone is no reason to refuse one.
pub(crate) fn proxy_allowed(request: &ResolvedRequest, allowed_hosts: &[String]) -> bool {
    let trusted = |proxy: &str| {
        let proxy = Url::parse(proxy).ok()?;
        let to = Destination::new(proxy.scheme(), proxy.host_str()?, proxy.port())?;
        Some(Destination { exposed: false, ..to }.allowed(allowed_hosts))
    };
    request.proxy_url().is_none_or(|proxy| trusted(proxy) == Some(true))
}

/// Whether the server is one of `hosts`: that of the URL, and that of a hand-written `Host` header (a shared front
/// server would route by it).
pub(crate) fn server_is_one_of(request: &ResolvedRequest, hosts: &[String]) -> bool {
    let Ok(url) = Url::parse(&request.url) else { return false };
    let named = |value: &str| split_host_port(value.trim()).is_some_and(|(host, port)| host_allowed(url.scheme(), host, port.or(url.port()), hosts));
    url_allowed(&url, hosts) && request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("host")).all(|(_, value)| named(value))
}

/// Whether a hand-written `Host` header leads somewhere else than the URL.
pub(crate) fn names_another_host(request: &ResolvedRequest) -> bool {
    let own = pattern_for_url(&request.url);
    !own.is_some_and(|own| server_is_one_of(request, &[own]))
}

/// Where a request carrying `secret` goes: the server, and the proxy the request names, which sees the address, and
/// everything of a plain http request.
pub(crate) fn check_destination(secret: &str, request: &ResolvedRequest, allowed_hosts: &[String]) -> Result<(), Blocked> {
    if server_is_one_of(request, allowed_hosts) && proxy_allowed(request, allowed_hosts) {
        return Ok(());
    }
    Err(Blocked { secret: secret.to_string(), allowed_hosts: allowed_hosts.to_vec() })
}

pub fn check(request: &ResolvedRequest, secrets: &SecretSet, allowed_hosts: &[String]) -> Result<(), Blocked> {
    match secret_in(request, secrets) {
        Some(secret) => check_destination(secret, request, allowed_hosts),
        None => Ok(()),
    }
}
