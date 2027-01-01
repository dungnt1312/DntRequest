//! The request side of a send record. Every field comes from the saved template, or from the
//! request resolved with `{{name}}` in place of each secret value; nothing is ever derived from
//! the real request, whose URL parser spells a secret in ways no search would find.

use crate::environment_store::{Environment, VarMap};
use crate::http_request_sender::ResolvedRequest;
use crate::http_request_resolve::resolve_with_boundary;
use crate::request_model::{AuthConfig, KeyValue, PartKind, RequestBody, RequestDoc};
use crate::request_payload::RequestPayload;
use crate::request_settings::ProxySetting;
use crate::secret_mask::SecretSet;
use crate::send_record::{MAX_RECORD_BODY_BYTES, MaskedSendRecord};
use crate::url_path_variables::UrlPart;
use crate::variable_substitution::unresolved;
use anyhow::Result;
use reqwest::Url;

const NOT_RECORDED: &str = "(not recorded)";
const OAUTH_TOKEN: &str = "{{oauth_access_token}}";
const MAX_METHOD_CHARS: usize = 20;

pub(crate) fn enabled(rows: &[KeyValue]) -> impl Iterator<Item = &KeyValue> {
    rows.iter().filter(|r| r.enabled && !r.key.trim().is_empty())
}

fn joined(rows: &[KeyValue]) -> String {
    enabled(rows).map(|r| format!("{}={}", r.key, r.value)).collect::<Vec<_>>().join("&")
}

/// Every text of the request that goes through substitution.
pub(crate) fn templates(doc: &RequestDoc) -> Vec<&str> {
    let mut texts = vec![doc.method.as_str(), doc.url.as_str()];
    texts.extend(doc.url_parts().into_iter().filter_map(|part| if let UrlPart::Variable { row, .. } = part { row } else { None }).map(|row| row.value.as_str()));
    for row in enabled(&doc.params).chain(enabled(&doc.headers)) {
        texts.extend([row.key.as_str(), row.value.as_str()]);
    }
    match &doc.auth {
        AuthConfig::None | AuthConfig::Inherit => {}
        AuthConfig::Bearer { token } => texts.push(token),
        AuthConfig::Basic { username, password } => texts.extend([username.as_str(), password.as_str()]),
        AuthConfig::ApiKey { key, value, .. } => texts.extend([key.as_str(), value.as_str()]),
        // Written out as a bearer token by `Inherited::apply`; kept in step with it.
        AuthConfig::Oauth2 => texts.push(OAUTH_TOKEN),
    }
    match &doc.body {
        RequestBody::None => {}
        RequestBody::Raw { content_type, text } => texts.extend([content_type.as_str(), text.as_str()]),
        RequestBody::Form { fields } => {
            for row in enabled(fields) {
                texts.extend([row.key.as_str(), row.value.as_str()]);
            }
        }
        RequestBody::Multipart { parts } => {
            for part in parts.iter().filter(|p| p.enabled) {
                texts.extend([part.key.as_str(), part.value.as_str(), part.content_type.as_str()]);
            }
        }
        RequestBody::Binary { path, content_type } => texts.extend([path.as_str(), content_type.as_str()]),
        RequestBody::Graphql { query, variables, operation_name } => texts.extend([query.as_str(), variables.as_str(), operation_name.as_str()]),
    }
    if let ProxySetting::Url { url } = &doc.settings.proxy {
        texts.push(url);
    }
    texts
}

/// Names of the secret variables (with a value) that `texts` refer to, whatever their length or
/// the encoding the sender applies to them.
pub(crate) fn secrets_in(texts: &[&str], environment: &Environment) -> Vec<String> {
    let names: Vec<String> = texts.iter().flat_map(|text| unresolved(text, &VarMap::new())).collect();
    let mut found: Vec<String> = Vec::new();
    for var in environment.variables.iter().filter(|v| v.secret && v.enabled && !v.value.is_empty()) {
        let key = var.key.trim();
        if names.iter().any(|n| n == key) && !found.iter().any(|f| f == key) {
            found.push(key.to_string());
        }
    }
    found
}

pub(crate) fn referenced_secrets(doc: &RequestDoc, environment: &Environment) -> Vec<String> {
    secrets_in(&templates(doc), environment)
}

/// The variables with `stand_in(name)` in place of each secret value.
pub(crate) fn vars_with_names(scope: &Environment, stand_in: impl Fn(&str) -> String) -> VarMap {
    let mut named = scope.vars();
    for var in scope.variables.iter().filter(|v| v.secret && v.enabled) {
        let key = var.key.trim();
        if let Some(value) = named.get_mut(key) {
            *value = stand_in(key);
        }
    }
    named
}

/// The variables with something that is no part of any value in place of each secret, so nothing
/// forms across it.
pub(crate) fn vars_without_secrets(scope: &Environment) -> VarMap {
    vars_with_names(scope, |_| "\u{0}".to_string())
}

/// The request as `real` was resolved, with `{{name}}` in place of each secret value.
pub(crate) fn resolve_with_names(doc: &RequestDoc, scope: &Environment, real: Option<&ResolvedRequest>) -> Result<ResolvedRequest> {
    let real_body = real.and_then(|real| real.body.as_ref());
    let boundary = match real_body {
        Some(RequestPayload::Multipart { boundary, .. }) => Some(boundary.as_str()),
        _ => None,
    };
    let mut shown = resolve_with_boundary(doc, &vars_with_names(scope, |name| format!("{{{{{name}}}}}")), boundary)?;
    if let (Some(shown), Some(real)) = (&mut shown.body, real_body) {
        shown.copy_file_sizes(real);
    }
    Ok(shown)
}

/// `{{name}}` as it was written: the URL parser encodes the braces and lower-cases a host.
pub(crate) fn restore_names(text: &str, scope: &Environment) -> String {
    let mut text = text.replace("%7B%7B", "{{").replace("%7D%7D", "}}");
    for var in scope.variables.iter().filter(|v| v.secret) {
        let key = var.key.trim();
        text = text.replace(&format!("{{{{{}}}}}", key.to_lowercase()), &format!("{{{{{key}}}}}"));
    }
    text
}

/// The URL as saved, with its path values and params, `{{names}}` not filled in.
pub(crate) fn template_url(doc: &RequestDoc, secrets: &SecretSet) -> String {
    let mut query = joined(&doc.params);
    if let AuthConfig::ApiKey { key, value, in_query: true } = &doc.auth {
        let pair = format!("{key}={value}");
        query = if query.is_empty() { pair } else { format!("{query}&{pair}") };
    }
    let mut url = doc.url_with_path_values().concat();
    if !query.is_empty() {
        url.push(if doc.url.contains('?') { '&' } else { '?' });
        url.push_str(&query);
    }
    secrets.mask(&url)
}

impl MaskedSendRecord {
    /// The request as the user saved it, secrets pasted into it hidden.
    pub(crate) fn describe_template(&mut self, doc: &RequestDoc, secrets: &SecretSet) {
        self.method = secrets.mask(&doc.method);
        self.url = template_url(doc, secrets);
        self.request_headers = enabled(&doc.headers).map(|r| (secrets.mask(&r.key), secrets.mask(&r.value))).collect();
        let body = match &doc.body {
            RequestBody::None => None,
            RequestBody::Raw { text, .. } => Some(text.clone()),
            RequestBody::Form { fields } => Some(joined(fields)),
            RequestBody::Multipart { parts } => {
                let lines = parts.iter().filter(|p| p.enabled).map(|p| match p.kind {
                    PartKind::Text => format!("{}={}", p.key, p.value),
                    PartKind::File => format!("{}=<file {}>", p.key, p.value),
                });
                Some(lines.collect::<Vec<_>>().join("\n"))
            }
            RequestBody::Binary { path, .. } => Some(format!("<file {path}>")),
            RequestBody::Graphql { query, variables, .. } => Some(format!("{query}\n{variables}")),
        };
        self.request_body = body.map(|b| secrets.mask_capped(&b, MAX_RECORD_BODY_BYTES).0);
    }

    /// What is kept of an agent's request that did not get past the checks: enough to recognise
    /// it, without the parts that hold values. Nothing is masked, since a mark would tell the
    /// agent that a guess was right.
    pub(crate) fn describe_refused(&mut self, doc: &RequestDoc) {
        self.method = doc.method.chars().take(MAX_METHOD_CHARS).collect();
        let address = doc.url.split(['?', '#']).next().unwrap_or_default();
        self.url = match address.split_once("://").and_then(|(scheme, rest)| Some((scheme, rest.split('/').next()?.rsplit_once('@')?.1, rest))) {
            // Without a user name and password.
            Some((scheme, host, rest)) => format!("{scheme}://{host}{}", rest.find('/').map_or("", |at| &rest[at..])),
            None => address.to_string(),
        };
        self.request_headers = enabled(&doc.headers).map(|r| (r.key.clone(), NOT_RECORDED.to_string())).collect();
        self.request_body = None;
    }

    /// `shown` is the request resolved with names; `None` when that is not possible (a secret is
    /// the port), then the template stays. Returns the masked body.
    pub(crate) fn describe_shown(&mut self, doc: &RequestDoc, scope: &Environment, shown: Option<&ResolvedRequest>, secrets: &SecretSet) -> Option<RequestPayload> {
        self.describe_template(doc, secrets);
        let shown = shown?;
        self.method = secrets.mask(&shown.method);
        self.url = secrets.mask(&restore_names(&shown.url, scope));
        self.host = Url::parse(&shown.url).ok().and_then(|u| u.host_str().map(|h| secrets.mask(&restore_names(h, scope)))).unwrap_or_default();
        // The Basic pair is encoded, so the name has to be put in by hand.
        let basic = match &doc.auth {
            AuthConfig::Basic { username, password } => secrets_in(&[password, username], scope).into_iter().next(),
            _ => None,
        };
        self.request_headers = shown
            .headers
            .iter()
            .map(|(name, value)| match &basic {
                Some(secret) if name.eq_ignore_ascii_case("authorization") => (name.clone(), format!("Basic {{{{{secret}}}}}")),
                _ => (secrets.mask(name), secrets.mask(value)),
            })
            .collect();
        let shown_body = shown.body.as_ref().map(|body| body.masked(secrets));
        self.request_body = shown_body.as_ref().map(|b| secrets.mask_capped(&b.shown_text(), MAX_RECORD_BODY_BYTES).0);
        // Of the shown body: the real size would tell how long the secret is. Files count in full.
        self.request_bytes = shown.body.as_ref().map_or(0, RequestPayload::size);
        self.unresolved = shown.unresolved.clone();
        shown_body
    }
}
