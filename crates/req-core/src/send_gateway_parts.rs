//! Small pieces of `send_gateway`: why a send stops, its cookies, its time limit, and what makes it
//! stay on the allowed hosts.

use crate::caller_policy::Caller;
use crate::cookie_jar_store::CookieJarStore;
use crate::cookie_session::CookieSession;
use crate::egress_guard::{Blocked, names_another_host};
use crate::http_request_sender::ResolvedRequest;
use crate::http_transfer::is_cancelled;
use crate::run_scope::RunScope;
use crate::secret_mask::SecretSet;
use crate::send_gateway_types::SendOutcome;
use crate::send_record::{MaskedSendRecord, SendResult};
use anyhow::{Result, anyhow};
use reqwest::Url;
use std::time::Duration;

/// Longest exchange an agent or a schedule may ask for.
const MAX_AGENT_TIMEOUT: Duration = Duration::from_secs(120);

/// Why nothing was sent, or nothing came back. The texts are masked.
pub(crate) enum Stop {
    Denied(String),
    Failed(String),
    /// A command gave no value. What it said (`for_user`, masked) is for the user's own screen; the record, the log
    /// and every other caller get `public`; an agent `for_agent` instead, when there is one.
    NoValue { public: String, for_user: String, for_agent: Option<String> },
    /// The user stopped it. For the caller it failed like any other.
    Cancelled(String),
    /// See `SendOutcome::Blocked`. `secrets`: names of those it carried, for the user's list of blocked hosts.
    Blocked { reason: String, add_host: Option<String>, secrets: Vec<String> },
    /// A hook waits for the user, or moved the request. No allowed host would help, so it is not in that list.
    HookRefused(String),
}

impl Stop {
    fn text(&self) -> &str {
        match self {
            Self::Denied(text) | Self::Failed(text) | Self::Cancelled(text) | Self::HookRefused(text) | Self::Blocked { reason: text, .. } | Self::NoValue { public: text, .. } => text,
        }
    }

    /// `text` = the error as it may be shown.
    pub fn after(error: &anyhow::Error, text: String) -> Self {
        if is_cancelled(error) { Self::Cancelled(text) } else { Self::Failed(text) }
    }

    pub fn error(self) -> anyhow::Error {
        anyhow!("{}", self.text())
    }

    pub fn outcome(self, mut record: Box<MaskedSendRecord>) -> SendOutcome {
        record.error = Some(self.text().to_string());
        record.outcome = match self {
            Self::Denied(_) => SendResult::Denied,
            Self::Failed(_) | Self::NoValue { .. } => SendResult::Failed,
            Self::Cancelled(_) => SendResult::Cancelled,
            Self::Blocked { .. } | Self::HookRefused(_) => SendResult::Blocked,
        };
        match self {
            Self::Denied(reason) => SendOutcome::Denied { reason, record },
            Self::Failed(error) | Self::Cancelled(error) => SendOutcome::Failed { error, record },
            Self::NoValue { public, for_user, for_agent } => {
                let error = match record.caller {
                    Caller::User => for_user,
                    caller if caller.is_agent() => for_agent.unwrap_or(public),
                    _ => public,
                };
                SendOutcome::Failed { error, record }
            }
            Self::Blocked { reason, add_host, .. } => SendOutcome::Blocked { reason, add_host, record },
            Self::HookRefused(reason) => SendOutcome::Blocked { reason, add_host: None, record },
        }
    }
}

/// What a request carries that may only go to an allowed host.
pub(crate) enum Cargo {
    Secret(String),
    Cookie(String),
    /// A file outside the workspace.
    File(String),
}

impl Cargo {
    pub fn name(&self) -> &str {
        match self {
            Self::Secret(name) | Self::Cookie(name) | Self::File(name) => name,
        }
    }

    pub fn reason(&self, blocked: &Blocked, mask: &SecretSet) -> String {
        match self {
            Self::Secret(_) => blocked.to_string(),
            Self::Cookie(name) => format!("Blocked: cookie \"{}\" may only be sent to {}. The request can also be sent without cookies (its setting \"cookies\"), and once the cookie is cleared the server can set a new one", mask.mask(name), blocked.hosts_text()),
            Self::File(path) => format!("Blocked: an agent may send the file \"{}\" (outside the workspace) only to an allowed host of the collection", mask.mask(path)),
        }
    }
}

pub(crate) fn timeout_of(request: &ResolvedRequest, default: Duration, caller: Caller) -> Duration {
    let wanted = request.settings.timeout_seconds.filter(|s| *s > 0).map_or(default, |s| Duration::from_secs(s.into()));
    if caller == Caller::User { wanted } else { wanted.min(MAX_AGENT_TIMEOUT.max(default)) }
}

pub(crate) fn cookie_session(jar: &Option<CookieJarStore>, request: &ResolvedRequest, environment: Option<&str>, allowed_hosts: &[String], caller: Caller, run: Option<&RunScope>) -> Result<CookieSession> {
    let allowed_hosts = (caller != Caller::User).then(|| allowed_hosts.to_vec());
    let other_host_named = names_another_host(request);
    match jar {
        Some(jar) if request.settings.cookies => {
            let cookies = run.and_then(RunScope::cookies).map_or_else(|| jar.jar(environment), Ok)?;
            Ok(CookieSession::new(cookies, true, allowed_hosts, other_host_named))
        }
        _ => Ok(CookieSession::new(Vec::new(), false, allowed_hosts, other_host_named)),
    }
}

pub(crate) fn own_cookie(headers: &[(String, String)]) -> Option<&str> {
    headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("cookie")).map(|(_, value)| value.as_str())
}

pub(crate) fn set_cookie_row(headers: &mut Vec<(String, String)>, value: String) {
    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("cookie"));
    headers.push(("Cookie".into(), value));
}

/// The headers of the first request with the jar's cookies: for the user's "Sent" view.
pub(crate) fn with_first_cookies(session: &CookieSession, request: &ResolvedRequest) -> Vec<(String, String)> {
    let mut headers = request.headers.clone();
    if let Some(value) = Url::parse(&request.url).ok().and_then(|url| session.header(&url, own_cookie(&headers))) {
        set_cookie_row(&mut headers, value);
    }
    headers
}
