//! The HTTP clients requests are sent with: one per combination of connection settings, kept so
//! that connections are reused. Redirects are followed by the sender itself.

use crate::host_certificates::CertificateMaterial;
use crate::request_settings::{HttpVersion, ProxySetting, RequestSettings};
use anyhow::{Result, anyhow, ensure};
use reqwest::{Client, Proxy, Url};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Enough for every combination in use; a proxy URL typed letter by letter must not pile up.
const MAX_CLIENTS: usize = 16;

#[derive(Clone, PartialEq, Eq, Hash)]
struct ClientKey {
    verify_tls: bool,
    proxy: ProxySetting,
    http_version: HttpVersion,
    certificates: Option<CertificateMaterial>,
}

/// The address may hold a filled-in secret, so no error quotes it.
fn proxy_of(url: &str) -> Result<Proxy> {
    let parsed = Url::parse(url).map_err(|e| anyhow!("the proxy URL of the request is invalid: {e}"))?;
    ensure!(matches!(parsed.scheme(), "http" | "https") && parsed.has_host(), "the proxy of the request must be an http or https URL");
    Proxy::all(parsed).map_err(|e| anyhow!("the proxy URL of the request is invalid: {}", e.without_url()))
}

fn build(key: &ClientKey) -> Result<Client> {
    let mut builder = Client::builder()
        .use_rustls_tls()
        // Unpacked by `response_body_reader`, which also counts the compressed bytes.
        .gzip(false)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .danger_accept_invalid_certs(!key.verify_tls);
    builder = match &key.proxy {
        ProxySetting::System => builder,
        ProxySetting::None => builder.no_proxy(),
        ProxySetting::Url { url } => builder.proxy(proxy_of(url)?),
    };
    builder = match key.http_version {
        HttpVersion::Auto => builder,
        HttpVersion::Http11 => builder.http1_only(),
        HttpVersion::Http2 => builder.http2_prior_knowledge(),
    };
    if let Some(certificates) = &key.certificates {
        builder = certificates.apply(builder)?;
    }
    builder.build().map_err(|e| anyhow!("couldn't create the HTTP client: {e}"))
}

/// `certificates` are those of the host being called: a client that has them serves no other host.
pub(crate) fn client_for(settings: &RequestSettings, certificates: Option<CertificateMaterial>) -> Result<Client> {
    static CLIENTS: LazyLock<Mutex<HashMap<ClientKey, Client>>> = LazyLock::new(Default::default);
    let key = ClientKey { verify_tls: settings.verify_tls, proxy: settings.proxy.clone(), http_version: settings.http_version, certificates };
    let mut clients = CLIENTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(client) = clients.get(&key) {
        return Ok(client.clone());
    }
    let client = build(&key)?;
    if clients.len() >= MAX_CLIENTS {
        clients.clear();
    }
    clients.insert(key, client.clone());
    Ok(client)
}
