//! The step of `send_gateway` between policy and wire: fills in the variables, collects what travels
//! along (secrets, cookies, files, certificates) and keeps it on the allowed hosts.

use crate::caller_policy::Caller;
use crate::cookie_jar_rules::StoredCookie;
use crate::cookie_session::CookieSession;
use crate::egress_guard::{Blocked, check_destination, pattern_for_url, proxy_allowed, secret_in, server_is_one_of, url_allowed};
use crate::host_certificates::HostCertificates;
use crate::http_request_sender::{ResolvedRequest, SendOptions, resolve_request};
use crate::request_file_access::{FileRights, open_files};
use crate::request_model::AuthConfig;
use crate::secret_mask::SecretSet;
use crate::send_gateway::Job;
use crate::send_gateway_parts::{Cargo, Stop, cookie_session, own_cookie};
use crate::send_record_request::{referenced_secrets, resolve_with_names};
use crate::variable_substitution::substitute;
use reqwest::Url;
use std::sync::Arc;

/// Shown when the request is only invalid once the real values are filled in.
const INVALID_VALUES: &str = "the request is not valid once its secret variables are filled in (a line break, a space or a bad address in a value, or an empty path variable?)";

/// The request with its variables filled in.
pub(crate) struct Filled {
    pub real: ResolvedRequest,
    /// The same with `{{name}}` for each secret; `None` when that is not a valid request.
    pub shown: Option<ResolvedRequest>,
    /// Hides every secret of the collection.
    pub mask: SecretSet,
    /// Secrets of the environment, which decide where the request may go.
    pub secrets: SecretSet,
    /// The first file outside the workspace, or why a file cannot be sent.
    pub files: Result<Option<String>, Stop>,
    /// Hidden files the user picked, for the question.
    pub hidden_files: Vec<String>,
}

pub(crate) fn fill_in(job: &Job) -> Result<Filled, Stop> {
    let (doc, vars) = (job.doc, job.scope.vars());
    let mut secrets = job.target.environment.as_ref().map(SecretSet::of).unwrap_or_default();
    let mut mask = job.target.mask.clone();
    if let AuthConfig::Basic { username, password } = &doc.auth {
        let (username, password) = (substitute(username, &vars), substitute(password, &vars));
        secrets.add_basic_pair(&username, &password);
        mask.add_basic_pair(&username, &password);
    }
    // The resolver quotes what it was given, so only the version with names may speak.
    let mut real = resolve_request(doc, &vars)
        .map_err(|_| Stop::Failed(resolve_with_names(doc, job.scope, None).err().map_or_else(|| INVALID_VALUES.to_string(), |error| mask.mask(&format!("{error:#}")))))?;
    let rights = FileRights { caller: job.caller, collection: job.target.folder.as_deref() };
    let opened = real.body.as_mut().map(|body| open_files(&job.ctx.workspace, body, rights)).transpose();
    let opened = opened.map(Option::unwrap_or_default).map_err(|error| Stop::Failed(mask.mask(&format!("{error:#}"))));
    let hidden_files = opened.as_ref().map(|opened| opened.hidden.iter().map(|file| mask.mask(file)).collect()).unwrap_or_default();
    let files = opened.map(|opened| opened.outside);
    let shown = resolve_with_names(doc, job.scope, Some(&real)).ok();
    Ok(Filled { real, shown, mask, secrets, files, hidden_files })
}

/// What travels with the request.
pub(crate) struct Load {
    /// Names of the secret variables, by reference (also a value too short to search for) or by
    /// value (also a pasted literal).
    pub secrets: Vec<String>,
    pub session: Arc<CookieSession>,
    /// The jar's cookies for the first address.
    pub cookies: Vec<StoredCookie>,
    pub certificates: HostCertificates,
    /// Host entry whose client certificate the first address is shown.
    pub client_certificate: Option<String>,
}

pub(crate) fn load_of(job: &Job, filled: &Filled, environment: Option<&str>) -> Result<Load, Stop> {
    let failed = |error: anyhow::Error| Stop::Failed(format!("{error:#}"));
    let mut secrets = referenced_secrets(job.doc, job.scope);
    let written = secret_in(&filled.real, &filled.secrets).map(String::from);
    secrets.extend(written.filter(|name| !secrets.contains(name)));
    // What the hook had read it may have put into this request in any form.
    for name in job.ctx.from_hook.iter().flat_map(|from| &from.carried) {
        if !secrets.contains(name) {
            secrets.push(name.clone());
        }
    }
    let session = Arc::new(cookie_session(&job.target.cookies, &filled.real, environment, &job.target.allowed_hosts, job.caller, job.ctx.run.as_deref()).map_err(failed)?);
    let url = Url::parse(&filled.real.url).ok();
    let cookies = url.as_ref().map(|url| session.matching(url, own_cookie(&filled.real.headers))).unwrap_or_default();
    let mut certificates = HostCertificates::load(job.ctx.workspace.data_dir()).map_err(failed)?;
    let shown = url.as_ref().and_then(|url| certificates.client_certificate_for(url));
    let client_certificate = shown.map(|entry| entry.host.clone());
    if job.caller != Caller::User {
        if let Some(entry) = shown.filter(|entry| !entry.allow_agents) {
            return Err(Stop::Denied(format!("Denied: only the user may use the client certificate for {}. The user can let agents and schedules use it in Settings > Certificates", entry.host)));
        }
        // A later hop is then not shown one either.
        certificates = certificates.for_agents();
    }
    Ok(Load { secrets, session, cookies, certificates, client_certificate })
}

pub(crate) struct Guarded {
    pub options: SendOptions,
    /// The destination was checked against the allowed hosts.
    pub checked: bool,
}

/// Whatever carries a secret or, for agents and schedules, a file from outside the workspace or a cookie that would not go
/// back to who set it (`CookieSession::needs_allowed_host`) stays on the allowed hosts, on every hop. The user's cookies
/// follow the jar's rules (except on a WebSocket, which needs an allowed host). A proxy named by the request (which an
/// agent may have written) must be an allowed host for every cookie.
pub(crate) fn guard(job: &Job, filled: &Filled, load: &Load, outside_file: Option<String>) -> Result<Guarded, Stop> {
    let allowed = &job.target.allowed_hosts;
    let mut options = SendOptions { cancel: job.ctx.cancel.clone(), cookies: Some(load.session.clone()), follow_redirect: None, certificates: load.certificates.clone(), stream: job.ctx.stream.clone().filter(|_| job.caller == Caller::User), in_run: job.ctx.run.is_some(), upgrade: job.ctx.upgrade.clone().filter(|_| job.caller == Caller::User) };
    let secret = load.secrets.first().cloned().map(Cargo::Secret);
    let is_user = job.caller == Caller::User;
    // Anybody on the way could read what it carries. A schedule's approval says so, an agent has none.
    let unchecked = job.caller.is_agent() && !filled.real.settings.verify_tls;
    if secret.is_none()
        && !proxy_allowed(&filled.real, allowed)
        && let Some(cargo) = load.cookies.first().map(|cookie| Cargo::Cookie(cookie.name.clone()))
    {
        let blocked = Blocked { secret: cargo.name().to_string(), allowed_hosts: allowed.clone() };
        let add_host = filled.real.proxy_url().and_then(pattern_for_url).filter(|host| filled.mask.find(host).is_none());
        return Err(Stop::Blocked { reason: format!("{} (the proxy of the request would read it)", cargo.reason(&blocked, &filled.mask)), add_host, secrets: load.secrets.clone() });
    }
    // A WebSocket stays open and is no page the cookie was made for: there the user's need it too.
    let url = Url::parse(&filled.real.url).ok();
    let needs_host = |cookie: &StoredCookie| filled.real.settings.websocket || unchecked || url.as_ref().is_none_or(|url| load.session.needs_allowed_host(cookie, url));
    let cookie = || load.cookies.iter().find(|cookie| needs_host(cookie)).map(|cookie| Cargo::Cookie(cookie.name.clone()));
    // An agent may not carry a file the user picked for one server to another one.
    let file = || outside_file.filter(|_| !is_user).map(Cargo::File);
    let Some(cargo) = secret.or_else(cookie).or_else(file) else {
        if unchecked || !proxy_allowed(&filled.real, allowed) {
            // They would read the cookies of a later hop.
            load.session.withhold();
        }
        return Ok(Guarded { options, checked: false });
    };
    if unchecked && !server_is_one_of(&filled.real, &job.target.hosts_without_certificate_check) {
        return Err(Stop::Denied(format!("Denied: this request does not check the server's certificate, so only the user may send it with {}. The user can allow it for one exact host: settings of the collection > Access > Allowed hosts", cargo.name())));
    }
    if let Err(blocked) = check_destination(cargo.name(), &filled.real, allowed) {
        // Offered only when the URL's host is what is missing and is no secret itself.
        let add_host = pattern_for_url(&filled.real.url).filter(|host| filled.mask.find(host).is_none());
        return Err(Stop::Blocked { reason: cargo.reason(&blocked, &filled.mask), add_host, secrets: load.secrets.clone() });
    }
    let allowed = allowed.clone();
    options.follow_redirect = Some(Arc::new(move |from, to| {
        // The user's leave for a server without a certificate check is for that one.
        let same_server = || (from.host_str(), from.port_or_known_default()) == (to.host_str(), to.port_or_known_default());
        // Never from TLS to clear text with a secret on board.
        url_allowed(to, &allowed) && !(from.scheme() == "https" && to.scheme() == "http") && (!unchecked || same_server())
    }));
    Ok(Guarded { options, checked: true })
}
