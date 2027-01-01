//! Turns a saved request plus variables into exactly what goes on the wire: substituted,
//! validated, auth applied, body encoded.

use crate::graphql_body::graphql_json;
use crate::http_request_sender::ResolvedRequest;
use crate::request_model::{AuthConfig, KeyValue, MultipartPart, PartKind, RequestBody, RequestDoc};
use crate::file_content_type::guess_content_type;
use crate::request_payload::{BodyFileRef, PartContent, RequestPayload, WirePart};
use crate::request_settings::ProxySetting;
use crate::url_query_codec::encode_pairs;
use crate::url_path_variables::filled_url;
use crate::variable_substitution::{VarMap, substitute, unresolved};
use anyhow::{Result, anyhow, bail, ensure};
use base64::Engine;
use reqwest::Url;
use reqwest::header::{HeaderName, HeaderValue};

/// Substitutes and remembers every variable that had no value.
struct Substituter<'a> {
    vars: &'a VarMap,
    missing: Vec<String>,
}

impl Substituter<'_> {
    fn apply(&mut self, text: &str) -> String {
        for name in unresolved(text, self.vars) {
            if !self.missing.contains(&name) {
                self.missing.push(name);
            }
        }
        substitute(text, self.vars)
    }

    /// Enabled rows with a non-empty key.
    fn rows(&mut self, rows: &[KeyValue]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for row in rows.iter().filter(|r| r.enabled) {
            let key = self.apply(&row.key).trim().to_string();
            if !key.is_empty() {
                out.push((key, self.apply(&row.value)));
            }
        }
        out
    }

    /// File paths are taken as written: a variable must not decide which file leaves the machine.
    fn part(&mut self, part: &MultipartPart) -> Result<WirePart> {
        let name = self.apply(&part.key).trim().to_string();
        let mut content_type = self.apply(&part.content_type).trim().to_string();
        let content = match part.kind {
            PartKind::Text => PartContent::Text(self.apply(&part.value)),
            PartKind::File => {
                if content_type.is_empty() {
                    content_type = guess_content_type(&part.value).to_string();
                }
                PartContent::File(BodyFileRef::new(part.value.trim()))
            }
        };
        ensure!(HeaderValue::from_str(&content_type).is_ok(), "the content type of part {name} has invalid characters");
        Ok(WirePart { name, content_type, content })
    }
}

fn parse_url(text: &str, missing: &[String]) -> Result<Url> {
    let text = text.trim();
    ensure!(!text.is_empty(), "the URL is empty");
    // `a.test/?next=http://b` has "://" but no scheme.
    let has_scheme = text.split_once("://").is_some_and(|(s, _)| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    let full = if has_scheme { text.to_string() } else { format!("http://{text}") };
    let hint = if missing.is_empty() { String::new() } else { format!(" (variables without a value: {})", missing.join(", ")) };
    let url = Url::parse(&full).map_err(|e| anyhow!("invalid URL \"{text}\": {e}{hint}"))?;
    ensure!(matches!(url.scheme(), "http" | "https"), "the URL must be http or https: \"{text}\"{hint}");
    Ok(url)
}

/// The http address of a WebSocket. Done before anything looks at the URL, so that the guard, the
/// cookies and the sender all judge the same scheme.
fn http_address(text: &str) -> String {
    let text = text.trim();
    for (scheme, http) in [("ws://", "http://"), ("wss://", "https://")] {
        if text.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)) {
            return format!("{http}{}", &text[scheme.len()..]);
        }
    }
    text.to_string()
}

/// Scheme, host and port that `text`, a URL or a proxy, goes to; `None` when it is no address with these variables.
pub(crate) fn wire_origin(text: &str, vars: &VarMap) -> Option<String> {
    let url = parse_url(&http_address(&substitute(text, vars)), &[]).ok()?;
    // `{{name}}` without a value passes as a host.
    Some(url.origin().ascii_serialization()).filter(|origin| !origin.contains("{{"))
}

/// Replaces any header of the same name: the auth tab wins over a hand-typed row.
fn set_header(headers: &mut Vec<(String, String)>, name: String, value: String) {
    headers.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
    headers.push((name, value));
}

/// Random, so it cannot occur in a part by accident.
fn new_boundary() -> Result<String> {
    let mut bytes = [0u8; 12];
    getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("cannot create the multipart boundary: {e}"))?;
    Ok(format!("----ReqStudio{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()))
}

pub fn resolve_request(doc: &RequestDoc, vars: &VarMap) -> Result<ResolvedRequest> {
    resolve_with_boundary(doc, vars, None)
}

/// `boundary` repeats that of an earlier resolve, so both describe the same body.
pub(crate) fn resolve_with_boundary(doc: &RequestDoc, vars: &VarMap, boundary: Option<&str>) -> Result<ResolvedRequest> {
    let mut sub = Substituter { vars, missing: Vec::new() };
    let mut method = sub.apply(&doc.method).trim().to_string();
    if method.is_empty() {
        method = "GET".into();
    }
    if reqwest::Method::from_bytes(method.as_bytes()).is_err() {
        bail!("invalid method: \"{method}\"");
    }
    let (raw_url, probe) = filled_url(doc, |text| sub.apply(text))?;
    let mut query = sub.rows(&doc.params);
    let mut headers = sub.rows(&doc.headers);

    match &doc.auth.clone().as_sent() {
        AuthConfig::Oauth2 => {}
        // Inherited auth is filled in from the folders before this point; what is left is none.
        AuthConfig::None | AuthConfig::Inherit => {}
        AuthConfig::Bearer { token } => {
            let value = format!("Bearer {}", sub.apply(token).trim());
            set_header(&mut headers, "Authorization".into(), value);
        }
        AuthConfig::Basic { username, password } => {
            let pair = format!("{}:{}", sub.apply(username), sub.apply(password));
            let value = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(pair));
            set_header(&mut headers, "Authorization".into(), value);
        }
        AuthConfig::ApiKey { key, value, in_query } => {
            let key = sub.apply(key).trim().to_string();
            let value = sub.apply(value);
            match (key.is_empty(), in_query) {
                (true, _) => {}
                (false, true) => query.push((key, value)),
                (false, false) => set_header(&mut headers, key, value),
            }
        }
    }

    let body = match &doc.body {
        RequestBody::None => None,
        RequestBody::Raw { content_type, text } => {
            let content_type = sub.apply(content_type).trim().to_string();
            add_content_type(&mut headers, content_type);
            Some(sub.apply(text).into_bytes().into())
        }
        RequestBody::Form { fields } => {
            let fields = sub.rows(fields);
            add_content_type(&mut headers, "application/x-www-form-urlencoded".into());
            Some(encode_pairs(&fields).into_bytes().into())
        }
        RequestBody::Multipart { parts } => {
            let boundary = match boundary {
                Some(boundary) => boundary.to_string(),
                None => new_boundary()?,
            };
            // Ours always wins: any other value would lack the boundary.
            set_header(&mut headers, "Content-Type".into(), format!("multipart/form-data; boundary={boundary}"));
            let parts = parts.iter().filter(|p| p.enabled && !p.key.trim().is_empty()).map(|p| sub.part(p)).collect::<Result<_>>()?;
            Some(RequestPayload::Multipart { boundary, parts })
        }
        RequestBody::Binary { path, content_type } => {
            let given = sub.apply(content_type).trim().to_string();
            add_content_type(&mut headers, if given.is_empty() { guess_content_type(path).to_string() } else { given });
            Some(RequestPayload::File(BodyFileRef::new(path.trim())))
        }
        RequestBody::Graphql { query, variables, operation_name } => {
            // Refused, not turned into POST: what is written, and shown in a question, is what is sent.
            ensure!(!matches!(method.as_str(), "GET" | "HEAD"), "a GraphQL body needs the method POST");
            add_content_type(&mut headers, "application/json".into());
            let json = graphql_json(&sub.apply(query), &sub.apply(variables), &sub.apply(operation_name))?;
            Some(json.into_bytes().into())
        }
    };

    for (name, value) in &headers {
        ensure!(HeaderName::from_bytes(name.as_bytes()).is_ok(), "invalid header name: {name:?}");
        ensure!(HeaderValue::from_bytes(value.as_bytes()).is_ok(), "the value of header {name} has invalid characters (line break?)");
    }

    let raw_url = if doc.settings.websocket { http_address(&raw_url) } else { raw_url };
    let mut url = parse_url(&raw_url, &sub.missing)?;
    // Whoever judges the address of a request does so without these values (`wire_origin`), so they must not be part of it.
    let same_server = |probe: &String| parse_url(probe, &[]).is_ok_and(|other| other.origin() == url.origin());
    ensure!(probe.as_ref().is_none_or(same_server), "a path variable cannot name the server: the URL has nothing in front of it that does");
    if !query.is_empty() {
        let added = if doc.settings.encode_url { encode_pairs(&query) } else { query.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&") };
        let joined = match url.query().filter(|q| !q.is_empty()) {
            Some(existing) => format!("{}&{added}", existing.trim_end_matches('&')),
            None => added,
        };
        url.set_query(Some(&joined));
    }
    let mut settings = doc.settings.clone();
    if let ProxySetting::Url { url } = &mut settings.proxy {
        *url = sub.apply(url).trim().to_string();
    }
    Ok(ResolvedRequest { method, url: url.into(), headers, body, unresolved: sub.missing, settings })
}

fn add_content_type(headers: &mut Vec<(String, String)>, content_type: String) {
    if !content_type.is_empty() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
        headers.push(("Content-Type".into(), content_type));
    }
}
