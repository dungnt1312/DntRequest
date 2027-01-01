//! Postman `auth` objects. v2.1 stores the fields as `[{key, value}]`, v2.0 as a plain object.

use crate::request_model::AuthConfig;
use serde_json::Value;

/// A scalar as text (Postman values may be numbers or booleans).
pub fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn field(fields: &Value, name: &str) -> String {
    match fields {
        Value::Array(rows) => rows.iter().find(|r| r["key"] == name).map(|r| scalar_text(&r["value"])).unwrap_or_default(),
        other => scalar_text(&other[name]),
    }
}

/// "Inherit" when `auth` is absent or says so; unsupported types are noted and give no auth.
pub fn map_auth(auth: &Value, owner: &str, skipped: &mut Vec<String>) -> AuthConfig {
    match auth["type"].as_str() {
        None | Some("inherit") => AuthConfig::Inherit,
        Some("noauth") => AuthConfig::None,
        Some("bearer") => AuthConfig::Bearer { token: field(&auth["bearer"], "token") },
        Some("basic") => AuthConfig::Basic { username: field(&auth["basic"], "username"), password: field(&auth["basic"], "password") },
        Some("apikey") => {
            let fields = &auth["apikey"];
            AuthConfig::ApiKey { key: field(fields, "key"), value: field(fields, "value"), in_query: field(fields, "in") == "query" }
        }
        Some("oauth2") => {
            skipped.push(format!("{owner}: oauth2 is kept as the kind of auth; set up the sign-in in the Auth section"));
            AuthConfig::Oauth2
        }
        Some(other) => {
            skipped.push(format!("{owner}: auth type {other} is not supported yet"));
            AuthConfig::None
        }
    }
}
