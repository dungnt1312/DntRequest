//! One saved request as it sits on disk (`<name>.req.json`): method, URL, params, headers, body and
//! auth. Plain serde JSON with defaults everywhere, so a hand-written or AI-written file with
//! missing fields still loads. The request's name is its file name, not a field.

use crate::request_assertions::Assertion;
use crate::request_captures::Capture;
use crate::request_hooks::Hooks;
use crate::request_settings::RequestSettings;
use serde::{Deserialize, Serialize};

fn yes() -> bool {
    true
}

/// One row of a params / headers / form table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyValue {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    /// Unticked rows stay in the file but are not sent.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// A note for people; never sent.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl Default for KeyValue {
    fn default() -> Self {
        Self { key: String::new(), value: String::new(), enabled: true, description: String::new() }
    }
}

impl KeyValue {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self { key: key.into(), value: value.into(), enabled: true, description: String::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    #[default]
    Text,
    File,
}

/// One part of a `multipart/form-data` body.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MultipartPart {
    #[serde(default)]
    pub key: String,
    #[serde(default, rename = "type")]
    pub kind: PartKind,
    /// The text, or the path of the file (see `request_file_access`).
    #[serde(default)]
    pub value: String,
    /// Empty = none for text, guessed from the file name for a file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_type: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl MultipartPart {
    pub fn text(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self { key: key.into(), kind: PartKind::Text, value: value.into(), content_type: String::new(), enabled: true, description: String::new() }
    }

    pub fn file(key: impl Into<String>, path: impl Into<String>) -> Self {
        Self { kind: PartKind::File, ..Self::text(key, path) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RequestBody {
    #[default]
    None,
    /// Text sent as is (JSON, XML, plain text) with this `Content-Type`.
    Raw {
        #[serde(default)]
        content_type: String,
        #[serde(default)]
        text: String,
    },
    /// `application/x-www-form-urlencoded`.
    Form {
        #[serde(default)]
        fields: Vec<KeyValue>,
    },
    /// `multipart/form-data`.
    Multipart {
        #[serde(default)]
        parts: Vec<MultipartPart>,
    },
    /// One file as the whole body.
    Binary {
        #[serde(default)]
        path: String,
        /// Empty = guessed from the file name.
        #[serde(default)]
        content_type: String,
    },
    /// A GraphQL query, sent as JSON; `variables` is the text of a JSON object.
    Graphql {
        #[serde(default)]
        query: String,
        #[serde(default)]
        variables: String,
        #[serde(default)]
        operation_name: String,
    },
}

impl RequestBody {
    /// Paths of the files this body sends, as written.
    pub fn file_paths(&self) -> Vec<&str> {
        match self {
            Self::Multipart { parts } => parts.iter().filter(|p| p.kind == PartKind::File).map(|p| p.value.as_str()).collect(),
            Self::Binary { path, .. } => vec![path],
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthConfig {
    #[default]
    None,
    /// The auth of the nearest parent folder that sets one.
    Inherit,
    Bearer {
        #[serde(default)]
        token: String,
    },
    Basic {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
    },
    /// `key: value` as a header, or as a query parameter when `in_query`.
    ApiKey {
        #[serde(default)]
        key: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        in_query: bool,
    },
    /// The OAuth 2 token of the environment (`oauth2_settings`), as a bearer token. How it is
    /// obtained is a trusted setting, so nothing of it stands here.
    Oauth2,
}

impl AuthConfig {
    /// OAuth 2 as what it is on the wire.
    pub(crate) fn as_sent(self) -> Self {
        match self {
            Self::Oauth2 => Self::Bearer { token: format!("{{{{{}}}}}", crate::oauth2_settings::ACCESS_TOKEN) },
            other => other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestDoc {
    /// Upper-case HTTP method.
    pub method: String,
    /// May contain `{{variables}}` and a query string (kept in sync with `params` by the editor).
    pub url: String,
    pub params: Vec<KeyValue>,
    /// One row per `:name` segment of `url` (`url_path_variables`); `enabled` means nothing here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path_variables: Vec<KeyValue>,
    pub headers: Vec<KeyValue>,
    pub body: RequestBody,
    pub auth: AuthConfig,
    /// Markdown notes about the request; files written before v0.2 call this `description`.
    #[serde(alias = "description")]
    pub docs: String,
    #[serde(skip_serializing_if = "RequestSettings::is_default")]
    pub settings: RequestSettings,
    /// What to keep from the answer as (secret) variables.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<Capture>,
    /// What the answer should look like.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assertions: Vec<Assertion>,
    /// How a collection run treats this request.
    #[serde(skip_serializing_if = "RunRules::is_default")]
    pub run: RunRules,
    /// Scripts around the send; they run only after the user's yes (`hook_approvals`).
    #[serde(skip_serializing_if = "Hooks::is_nothing")]
    pub hooks: Hooks,
    /// Inherited hooks this request does not run, as `HookPlace::skip_name`.
    #[serde(rename = "skipInherited", skip_serializing_if = "Vec::is_empty")]
    pub skip_inherited: Vec<String>,
}

/// Only `skip` and one condition: anything more would be a language of its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRules {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only_if: Option<RunCondition>,
}

impl RunRules {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Sent only when the variable has a value, or exactly the value `equals`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunCondition {
    pub variable: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub equals: Option<String>,
}

impl RequestDoc {
    /// A request made in the app or by a tool: it takes its auth from its folder. A file without
    /// `auth` keeps meaning "no auth".
    pub fn new_inheriting() -> Self {
        Self { auth: AuthConfig::Inherit, ..Self::default() }
    }
}

impl Default for RequestDoc {
    fn default() -> Self {
        Self {
            method: "GET".into(),
            url: String::new(),
            params: Vec::new(),
            path_variables: Vec::new(),
            headers: Vec::new(),
            body: RequestBody::None,
            auth: AuthConfig::None,
            docs: String::new(),
            settings: RequestSettings::default(),
            captures: Vec::new(),
            assertions: Vec::new(),
            run: RunRules::default(),
            hooks: Hooks::default(),
            skip_inherited: Vec::new(),
        }
    }
}

/// Methods offered by the editor (any other text in a file is still sent as written).
pub const HTTP_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];
