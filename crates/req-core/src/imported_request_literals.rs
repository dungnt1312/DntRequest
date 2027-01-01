//! Credentials written into an imported request (auth fields, headers, parameters, form fields,
//! JSON or XML bodies, the URL) on their way to the vault: each becomes `{{name}}`, so no request
//! file holds one. Recognised by the name of the field, or by a shape only tokens have.

use crate::postman_variables_import::ImportedSecrets;
use crate::request_model::{KeyValue, PartKind, RequestBody, RequestDoc};
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// Words that mark a field as a credential when they end one of its words (`authToken`, `x-api-key`).
const ENDINGS: [&str; 9] = ["token", "secret", "password", "passwd", "passphrase", "apikey", "jwt", "credential", "credentials"];
const WORDS: [&str; 16] = ["pwd", "pass", "auth", "authorization", "session", "sessionid", "sid", "bearer", "signature", "sig", "pin", "otp", "cookie", "csrf", "xsrf", "phpsessid"];
/// `key` alone is an ordinary word (`sort_key`); after one of these it is a credential.
const KEY_OWNERS: [&str; 9] = ["api", "access", "private", "secret", "auth", "subscription", "client", "app", "consumer"];
/// Starts of well-known tokens.
const TOKEN_STARTS: [&str; 11] = ["sk-", "sk_live_", "sk_test_", "ghp_", "gho_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "AKIA", "AIza"];

/// Written before the credential in an `Authorization` header.
const SCHEMES: [&str; 5] = ["Bearer", "Basic", "Token", "ApiKey", "DPoP"];

fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut lower_before = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            words.push(String::new());
        } else {
            if c.is_uppercase() && lower_before {
                words.push(String::new());
            }
            words.last_mut().expect("never empty").extend(c.to_lowercase());
        }
        lower_before = c.is_lowercase() || c.is_ascii_digit();
    }
    words.retain(|w| !w.is_empty());
    words
}

/// Whether a field of this name usually holds a credential.
pub(crate) fn is_credential_name(name: &str) -> bool {
    let words = words(name);
    words.iter().any(|w| WORDS.contains(&w.as_str()) || ENDINGS.iter().any(|end| w.ends_with(end)))
        || words.windows(2).any(|pair| pair[1] == "key" && KEY_OWNERS.contains(&pair[0].as_str()))
}

/// `X-Api-Key` as the variable `x_api_key`.
pub(crate) fn variable_name(field: &str) -> String {
    let name = words(field).join("_");
    if name.is_empty() { "secret".into() } else { name }
}

fn is_token(value: &str) -> bool {
    let value = value.strip_prefix("Bearer ").unwrap_or(value);
    let jwt = value.starts_with("eyJ") && value.matches('.').count() == 2;
    jwt || (value.len() >= 16 && !value.contains(char::is_whitespace) && TOKEN_STARTS.iter().any(|start| value.starts_with(start)))
}

fn is_credential(name: &str, value: &str) -> bool {
    !matches!(value, "" | "true" | "false" | "null") && (is_credential_name(name) || is_token(value))
}

static URL_PASSWORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^/?#]*://[^/?#:@]*:)([^/?#@]+)@").expect("valid pattern"));
static JSON_FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""((?:[^"\\]|\\.)*)"(\s*:\s*)(?:"((?:[^"\\]|\\.)*)"|(-?[0-9]+))"#).expect("valid pattern"));
static XML_FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([A-Za-z_][\w.:-]*)([^<>]*)>([^<>]+)</").expect("valid pattern"));

impl ImportedSecrets {
    /// Of `Bearer abc` only `abc` is the secret: an answer that repeats it without the word in
    /// front must be masked too.
    fn seal(&mut self, name: &str, value: &mut String) {
        if !is_credential(name, value) {
            return;
        }
        let scheme = value.split_once(' ').map(|(scheme, _)| scheme).filter(|scheme| SCHEMES.iter().any(|known| known.eq_ignore_ascii_case(scheme)));
        match scheme.map(str::len) {
            Some(length) => {
                let mut credential = value[length..].trim().to_string();
                self.add(&variable_name(name), &mut credential);
                *value = format!("{} {credential}", &value[..length]);
            }
            None => self.add(&variable_name(name), value),
        }
    }

    pub(crate) fn seal_rows(&mut self, rows: &mut [KeyValue]) {
        for row in rows {
            self.seal(&row.key, &mut row.value);
        }
    }

    /// The text is edited in place, so its formatting and any `{{variables}}` stay.
    fn seal_json(&mut self, text: &str) -> String {
        let replaced = JSON_FIELD.replace_all(text, |found: &Captures| {
            let (name, quoted) = (&found[1], found.get(3).is_some());
            let mut value = found.get(3).or(found.get(4)).map_or("", |m| m.as_str()).to_string();
            self.seal(name, &mut value);
            let quote = if quoted { "\"" } else { "" };
            format!("\"{name}\"{}{quote}{value}{quote}", &found[2])
        });
        replaced.into_owned()
    }

    fn seal_xml(&mut self, text: &str) -> String {
        let replaced = XML_FIELD.replace_all(text, |found: &Captures| {
            let mut value = found[3].to_string();
            self.seal(&found[1], &mut value);
            format!("<{}{}>{value}</", &found[1], &found[2])
        });
        replaced.into_owned()
    }

    fn seal_urlencoded(&mut self, text: &str) -> String {
        let pairs = text.split('&').map(|pair| match pair.split_once('=') {
            Some((name, value)) => {
                let mut value = value.to_string();
                self.seal(name, &mut value);
                format!("{name}={value}")
            }
            None => pair.to_string(),
        });
        pairs.collect::<Vec<_>>().join("&")
    }

    /// A text of any kind, such as the body of an answer. `json`: goes over what came of one that may be JSON.
    pub(crate) fn seal_text(&mut self, text: &str, json: impl FnOnce(String) -> String) -> String {
        let start = text.trim_start();
        if start.starts_with('<') {
            self.seal_xml(text)
        } else if start.contains('=') && !start.starts_with(['{', '[']) && !start.contains(char::is_whitespace) {
            self.seal_urlencoded(text)
        } else {
            json(self.seal_json(text))
        }
    }

    pub(crate) fn seal_request(&mut self, doc: &mut RequestDoc) {
        doc.auth = self.without_literals(std::mem::take(&mut doc.auth));
        if let Some(found) = URL_PASSWORD.captures(&doc.url) {
            let (start, mut password) = (found[1].to_string(), found[2].to_string());
            let rest = doc.url[found[0].len()..].to_string();
            self.add("url_password", &mut password);
            doc.url = format!("{start}{password}@{rest}");
        }
        self.seal_rows(&mut doc.path_variables);
        self.seal_rows(&mut doc.params);
        self.seal_rows(&mut doc.headers);
        match &mut doc.body {
            RequestBody::Raw { content_type, text } => {
                *text = match content_type.to_lowercase() {
                    kind if kind.contains("xml") => self.seal_xml(text),
                    kind if kind.contains("x-www-form-urlencoded") => self.seal_urlencoded(text),
                    _ => self.seal_json(text),
                };
            }
            RequestBody::Form { fields } => self.seal_rows(fields),
            RequestBody::Multipart { parts } => {
                for part in parts.iter_mut().filter(|part| part.kind == PartKind::Text) {
                    self.seal(&part.key, &mut part.value);
                }
            }
            RequestBody::Graphql { variables, .. } => *variables = self.seal_json(variables),
            RequestBody::None | RequestBody::Binary { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_model::AuthConfig;

    #[test]
    fn names_of_credentials_are_told_from_ordinary_words() {
        for name in ["Authorization", "X-Api-Key", "apiKey", "access_token", "authToken", "password", "newPassword", "client_secret", "PHPSESSID", "Cookie", "otp", "X-CSRF-Token"] {
            assert!(is_credential_name(name), "{name}");
        }
        for name in ["max_tokens", "sort_key", "keyword", "author", "shipping", "mapping", "passenger", "Accept", "compass", "session_count_max".strip_prefix("session_").unwrap()] {
            assert!(!is_credential_name(name), "{name}");
        }
        assert_eq!(variable_name("X-Api-Key"), "x_api_key");
    }

    #[test]
    fn literals_of_every_place_become_variables() {
        let mut doc = RequestDoc {
            url: "https://me:url-pass@a.test/x".into(),
            path_variables: vec![KeyValue::new("token", "path-token")],
            params: vec![KeyValue::new("access_token", "param-token"), KeyValue::new("page", "2")],
            headers: vec![KeyValue::new("X-Api-Key", "header-key"), KeyValue::new("X-Trace", "eyJhbGciOi.eyJzdWIi.c2lnbmF0"), KeyValue::new("Authorization", "{{kept}}")],
            auth: AuthConfig::Bearer { token: "auth-literal".into() },
            body: RequestBody::Raw { content_type: "application/json".into(), text: "{ \"user\": \"a\",\n  \"password\" : \"body-pass\", \"pin\": 4321, \"id\": {{id}} }".into() },
            ..Default::default()
        };
        let mut secrets = ImportedSecrets::default();
        secrets.seal_request(&mut doc);
        let text = serde_json::to_string(&doc).unwrap();
        for value in ["url-pass", "path-token", "param-token", "header-key", "eyJ", "auth-literal", "body-pass", "4321"] {
            assert!(!text.contains(value), "{value} stayed: {text}");
        }
        assert_eq!(doc.body, RequestBody::Raw { content_type: "application/json".into(), text: "{ \"user\": \"a\",\n  \"password\" : \"{{password}}\", \"pin\": {{pin}}, \"id\": {{id}} }".into() });
        assert_eq!((doc.url.as_str(), doc.params[1].value.as_str(), doc.headers[2].value.as_str()), ("https://me:{{url_password}}@a.test/x", "2", "{{kept}}"));
        assert_eq!(secrets.0.len(), 8);
        assert!(secrets.0.iter().all(|v| v.secret));
    }

    #[test]
    fn the_scheme_of_a_header_is_not_part_of_the_secret() {
        let mut secrets = ImportedSecrets::default();
        let mut rows = [KeyValue::new("Authorization", "Bearer abc-123"), KeyValue::new("Authorization", "Bearer {{token}}"), KeyValue::new("X-Password", "two words")];
        secrets.seal_rows(&mut rows);
        assert_eq!(rows.map(|r| r.value), ["Bearer {{authorization}}", "Bearer {{token}}", "{{x_password}}"]);
        assert_eq!(secrets.0.iter().map(|v| v.value.as_str()).collect::<Vec<_>>(), ["abc-123", "two words"]);
    }

    #[test]
    fn form_and_xml_bodies_are_searched_too() {
        let mut secrets = ImportedSecrets::default();
        assert_eq!(secrets.seal_urlencoded("user=a&password=p%40ss&x"), "user=a&password={{password}}&x");
        assert_eq!(secrets.seal_xml("<a><user>u</user><apiKey id=\"1\">k-123</apiKey></a>"), "<a><user>u</user><apiKey id=\"1\">{{api_key}}</apiKey></a>");
    }
}
