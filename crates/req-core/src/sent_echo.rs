//! "What exactly did we send?" for the owner's own screen. [`send_for_user`] is the only way to
//! get it; agents and tools use `send` / `send_saved`, which never return the resolved request.
//! `SentEcho` has no `Debug`, `Clone` or `Serialize`, so it cannot end up in a log by accident.

use crate::cookie_session::CookieSession;
use crate::http_request_sender::{ResolvedRequest, default_headers};
use crate::item_path::ItemPath;
use crate::request_model::{AuthConfig, RequestDoc};
use crate::request_payload::RequestPayload;
use crate::send_gateway::{SendContext, SendOutcome, dispatch};
use crate::send_record::MaskedSendRecord;
use crate::send_gateway_parts::with_first_cookies;
use crate::send_record_request::{resolve_with_names, vars_with_names};
use crate::send_target::load_target;
use crate::caller_policy::Caller;
use crate::variable_substitution::substitute;
use anyhow::Result;

/// The request as shown on screen.
pub struct SentView {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

pub struct SentEcho {
    revealed: SentView,
    masked: SentView,
    masked_body: Option<RequestPayload>,
}

impl SentEcho {
    pub(crate) fn new(real: &ResolvedRequest, record: &MaskedSendRecord, cookies: &CookieSession, masked_body: Option<RequestPayload>) -> Self {
        let added = default_headers(real);
        let with_defaults = |headers: &[(String, String)]| headers.iter().chain(&added).cloned().collect();
        let revealed = SentView {
            method: real.method.clone(),
            url: real.url.clone(),
            headers: with_defaults(&with_first_cookies(cookies, real)),
            body: real.body.as_ref().map(|b| b.shown_text()),
        };
        let masked = SentView {
            method: record.method.clone(),
            url: record.url.clone(),
            headers: with_defaults(&record.request_headers),
            body: record.request_body.clone(),
        };
        Self { revealed, masked, masked_body }
    }

    /// The body with secrets as `{{name}}` and files by path.
    pub fn masked_body(&self) -> Option<&RequestPayload> {
        self.masked_body.as_ref()
    }

    /// Secrets as `{{name}}`: what is shown first and what may be copied for sharing.
    pub fn masked(&self) -> &SentView {
        &self.masked
    }

    /// The real values; only for the screen, after the owner asked.
    pub fn revealed(&self) -> &SentView {
        &self.revealed
    }
}

/// Sends as the owner (never as an agent) and also returns what went on the wire.
pub fn send_for_user(ctx: &SendContext, path: Option<&ItemPath>, doc: &RequestDoc, environment: Option<&str>) -> (SendOutcome, Option<SentEcho>) {
    let collection = path.and_then(|p| p.parent().map(|_| p.collection()));
    let mut echo = None;
    let outcome = dispatch(ctx, doc, collection, path, environment, Caller::User, Some(&mut echo));
    (outcome, echo)
}

/// The request with secrets as `{{name}}`, without sending it: for "Copy as cURL".
pub fn masked_request(ctx: &SendContext, collection: Option<&str>, path: Option<&ItemPath>, environment: Option<&str>, doc: &RequestDoc) -> Result<ResolvedRequest> {
    masked_with_basic(ctx, collection, path, environment, doc).map(|masked| masked.request)
}

pub(crate) struct MaskedRequest {
    pub request: ResolvedRequest,
    pub basic: Option<(String, String)>,
    /// Variables of the environment that get their value from a command.
    pub from_command: Vec<String>,
}

/// Also gives user name and password of Basic auth, by name where they are secret: encoded into the
/// header they could no longer be filled in by hand.
pub(crate) fn masked_with_basic(ctx: &SendContext, collection: Option<&str>, path: Option<&ItemPath>, environment: Option<&str>, doc: &RequestDoc) -> Result<MaskedRequest> {
    let target = load_target(ctx, collection, path, environment)?;
    let doc = &target.inherited.apply(doc);
    let scope = target.inherited.scope(target.environment.as_ref());
    let vars = scope.vars();
    let mut mask = target.mask;
    let mut basic = None;
    if let AuthConfig::Basic { username, password } = &doc.auth {
        mask.add_basic_pair(&substitute(username, &vars), &substitute(password, &vars));
        let named = vars_with_names(&scope, |name| format!("{{{{{name}}}}}"));
        basic = Some((mask.mask(&substitute(username, &named)), mask.mask(&substitute(password, &named))));
    }
    let shown = resolve_with_names(doc, &scope, None).map_err(|e| anyhow::anyhow!("{}", mask.mask(&format!("{e:#}"))))?;
    let mut record = MaskedSendRecord::new(Caller::User, collection, environment);
    let body = record.describe_shown(doc, &scope, Some(&shown), &mask);
    let request = ResolvedRequest {
        method: record.method,
        url: record.url,
        headers: record.request_headers,
        body,
        unresolved: record.unresolved,
        settings: doc.settings.clone(),
    };
    Ok(MaskedRequest { request, basic, from_command: target.commands.names() })
}
