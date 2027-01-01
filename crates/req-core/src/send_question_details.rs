//! What the user must know before saying yes to a send: where it really goes, which secrets it
//! carries, how big it is. For the prompt only; none of this is given to an agent.

use crate::cookie_jar_rules::StoredCookie;
use crate::environment_store::Environment;
use crate::http_request_sender::ResolvedRequest;
use crate::request_captures::{Capture, CaptureScope};
use crate::request_payload::RequestPayload;
use crate::secret_mask::SecretSet;
use crate::send_record_request::restore_names;
use reqwest::Url;

const HIDDEN: &str = "(cannot be shown without its secrets)";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SendDetails {
    /// `https://api.example.com:443`, after filling in the variables. The host is `{{name}}` when
    /// it is itself a secret (`host_is_secret`).
    pub destination: String,
    pub host_is_secret: bool,
    /// Path and query with `{{names}}`.
    pub path: String,
    /// Secret variables the request carries.
    pub secrets: Vec<String>,
    /// `for api.test: sid, lang`, one entry per domain; names only.
    pub cookies: Vec<String>,
    pub header_names: Vec<String>,
    /// Files included.
    pub body_bytes: usize,
    /// The body has the value of a command that has not run yet, so its size is a guess.
    pub body_is_estimate: bool,
    /// Files the body sends, as written in the request.
    pub files: Vec<String>,
    /// Those of them that are hidden files (names starting with a dot), which often hold passwords.
    pub hidden_files: Vec<String>,
    /// Proxy named by the request itself, `http://host:port`.
    pub proxy: Option<String>,
    pub tls_unverified: bool,
    /// Host entry of Settings > Certificates whose client certificate is presented.
    pub client_certificate: Option<String>,
    /// What the answer changes: `token: secret variable of the environment`.
    pub captures: Vec<String>,
    /// Scripts that run around the send, in order: `collection before`.
    pub hooks: Vec<String>,
    /// The hook that wants this send, and the request it belongs to: `collection before of shop/orders`.
    pub sent_by: Option<String>,
}

/// Whether the host was made from a secret. A secret that is a whole address does not count: its
/// host is what the allow-list names.
fn made_from_secret(host: &str, named_host: &str, scope: &Environment) -> bool {
    let is_address = |value: &str| value.contains("://") && Url::parse(value.trim()).is_ok_and(|url| url.host_str() == Some(host));
    let mut used = scope.variables.iter().filter(|v| v.secret && v.enabled && named_host.contains(&format!("{{{{{}}}}}", v.key.trim())));
    used.any(|v| !is_address(&v.value))
}

fn by_domain(cookies: &[StoredCookie]) -> Vec<String> {
    let mut domains: Vec<(&str, Vec<&str>)> = Vec::new();
    for cookie in cookies {
        match domains.iter_mut().find(|(domain, _)| *domain == cookie.domain) {
            Some((_, names)) => names.push(&cookie.name),
            None => domains.push((&cookie.domain, vec![&cookie.name])),
        }
    }
    domains.into_iter().map(|(domain, names)| format!("for {domain}: {}", names.join(", "))).collect()
}

/// Without a user name and password; a secret in it by name.
fn proxy(shown: Option<&ResolvedRequest>, scope: &Environment, mask: &SecretSet) -> String {
    let url = shown.and_then(ResolvedRequest::proxy_url).and_then(|proxy| Url::parse(proxy).ok());
    let address = url.and_then(|url| Some(format!("{}://{}:{}", url.scheme(), restore_names(url.host_str()?, scope), url.port_or_known_default()?)));
    address.map_or_else(|| HIDDEN.to_string(), |address| mask.mask(&address))
}

/// The captures of a request as lines for the prompt.
pub(crate) fn capture_lines(captures: &[Capture], mask: &SecretSet) -> Vec<String> {
    let place = |scope| if scope == CaptureScope::Run { "for this run only" } else { "secret variable of the environment" };
    captures.iter().filter(|c| c.is_active()).map(|c| format!("{}: {}", mask.mask(c.into.trim()), place(c.scope))).collect()
}

pub(crate) fn details(real: &ResolvedRequest, shown: Option<&ResolvedRequest>, scope: &Environment, mask: &SecretSet, secrets: Vec<String>, cookies: &[StoredCookie]) -> SendDetails {
    let parsed = Url::parse(&real.url).ok();
    let named = shown.and_then(|s| Url::parse(&s.url).ok());
    let host = parsed.as_ref().and_then(Url::host_str).unwrap_or("?").to_string();
    let named_host = named.as_ref().and_then(Url::host_str).map(|h| restore_names(h, scope));
    let is_part = named_host.as_ref().is_some_and(|named| made_from_secret(&host, named, scope)) || mask.find(&host).is_some();
    let shown_host = if is_part { named_host.unwrap_or_else(|| mask.mask(&host)) } else { host };
    let port = parsed.as_ref().and_then(Url::port_or_known_default).map(|p| format!(":{p}")).unwrap_or_default();
    let path = named.as_ref().map(|u| match u.query() {
        Some(query) => format!("{}?{query}", u.path()),
        None => u.path().to_string(),
    });
    SendDetails {
        destination: format!("{}://{shown_host}{port}", parsed.as_ref().map_or("?", Url::scheme)),
        host_is_secret: is_part,
        path: path.map(|p| mask.mask(&restore_names(&p, scope))).unwrap_or_else(|| HIDDEN.into()),
        secrets,
        cookies: by_domain(cookies),
        header_names: shown.map(|s| s.headers.iter().map(|(name, _)| mask.mask(name)).collect()).unwrap_or_default(),
        body_is_estimate: false,
        body_bytes: real.body.as_ref().map_or(0, RequestPayload::size),
        files: real.body.as_ref().map(|body| body.file_paths().into_iter().map(|path| mask.mask(path)).collect()).unwrap_or_default(),
        hidden_files: Vec::new(),
        proxy: real.proxy_url().map(|_| proxy(shown, scope, mask)),
        tls_unverified: !real.settings.verify_tls,
        client_certificate: None,
        captures: Vec::new(),
        hooks: Vec::new(),
        sent_by: None,
    }
}
