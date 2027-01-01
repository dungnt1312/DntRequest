//! OpenAPI security schemes as request auth. A scheme only tells how to sign in, so every credential
//! becomes a named secret variable with an empty value.

use crate::openapi_document::SpecDocument;
use crate::request_model::AuthConfig;
use serde_json::Value;
use std::collections::BTreeSet;

pub(crate) struct Security<'a> {
    spec: &'a SpecDocument,
    /// What the whole API asks for.
    pub shared: AuthConfig,
    shared_requirement: Value,
    /// The file names a default; without one, an operation that says nothing needs no sign-in.
    has_default: bool,
    pub secrets: BTreeSet<String>,
    pub notes: Vec<String>,
}

fn variable(name: &str) -> String {
    format!("{{{{{name}}}}}")
}

impl<'a> Security<'a> {
    pub fn read(spec: &'a SpecDocument) -> Self {
        let has_default = spec.root["security"].is_array();
        // Many files only write it at each operation: the first one that signs in stands for all.
        let operations = || spec.root["paths"].as_object().into_iter().flatten().flat_map(|(_, item)| item.as_object().into_iter().flatten()).map(|(_, operation)| &operation["security"]);
        let first = operations().find(|r| r.as_array().is_some_and(|list| list.iter().any(|a| a.as_object().is_some_and(|a| !a.is_empty()))));
        let shared_requirement = if has_default { spec.root["security"].clone() } else { first.cloned().unwrap_or_default() };
        let mut security = Self { spec, shared: AuthConfig::None, shared_requirement, has_default, secrets: BTreeSet::new(), notes: Vec::new() };
        security.shared = security.auth_of(&security.shared_requirement.clone());
        security
    }

    fn scheme(&self, name: &str) -> &'a Value {
        let schemes = if self.spec.swagger2 { &self.spec.root["securityDefinitions"] } else { &self.spec.root["components"]["securitySchemes"] };
        self.spec.resolve(&schemes[name]).unwrap_or(&Value::Null)
    }

    fn secret(&mut self, name: &str) -> String {
        self.secrets.insert(name.to_string());
        variable(name)
    }

    fn note(&mut self, text: String) {
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    /// One scheme; `None` when requests here cannot carry it.
    fn map(&mut self, name: &str) -> Option<AuthConfig> {
        let scheme = self.scheme(name);
        let kind = scheme["type"].as_str().unwrap_or_default().to_ascii_lowercase();
        let http = scheme["scheme"].as_str().unwrap_or_default().to_ascii_lowercase();
        match (kind.as_str(), http.as_str()) {
            ("basic", _) | ("http", "basic") => Some(AuthConfig::Basic { username: self.secret("auth_username"), password: self.secret("auth_password") }),
            ("http", "bearer") => Some(AuthConfig::Bearer { token: self.secret("auth_token") }),
            ("apikey", _) => match (scheme["name"].as_str(), scheme["in"].as_str()) {
                (Some(key), Some(place @ ("header" | "query"))) => Some(AuthConfig::ApiKey { key: key.to_string(), value: self.secret("api_key"), in_query: place == "query" }),
                _ => {
                    self.note(format!("Security scheme {name}: an API key in a cookie is not supported; add the Cookie header by hand"));
                    None
                }
            },
            ("oauth2" | "openidconnect", _) => {
                self.note(format!("Security scheme {name} is OAuth2: requests send the token in {{{{oauth_access_token}}}}; set up OAuth2 in the Auth section of a request, or fill the variable"));
                Some(AuthConfig::Bearer { token: self.secret("oauth_access_token") })
            }
            _ => {
                self.note(format!("Security scheme {name} ({}) is not supported", if kind.is_empty() { "not described in the file" } else { &kind }));
                None
            }
        }
    }

    /// The first alternative that can be carried. An empty list, or an empty alternative first,
    /// means that no sign-in is needed.
    fn auth_of(&mut self, requirement: &Value) -> AuthConfig {
        for alternative in requirement.as_array().into_iter().flatten() {
            let names: Vec<&String> = alternative.as_object().into_iter().flatten().map(|(name, _)| name).collect();
            if names.is_empty() {
                return AuthConfig::None;
            }
            if names.len() > 1 {
                self.note(format!("{} are needed together; only the first is set up", names.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(" and ")));
            }
            if let Some(auth) = names.into_iter().find_map(|name| self.map(name)) {
                return auth;
            }
        }
        AuthConfig::None
    }

    pub fn of_operation(&mut self, operation: &Value) -> AuthConfig {
        match &operation["security"] {
            own @ Value::Array(_) if *own != self.shared_requirement => {
                let auth = self.auth_of(own);
                if auth == self.shared { AuthConfig::Inherit } else { auth }
            }
            Value::Null if !self.has_default && self.shared != AuthConfig::None => AuthConfig::None,
            _ => AuthConfig::Inherit,
        }
    }
}
