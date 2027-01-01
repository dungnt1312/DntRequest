//! How an environment gets its OAuth 2 token. All of it is trusted: it lives in the vault, where no
//! tool can write, because whoever may change the token endpoint receives the client secret. The
//! access token itself is an ordinary secret variable of the environment, so requests use it under
//! the same rules as any other secret.

use crate::captured_values::{Keeper, Place};
use crate::collection_environment_store::CollectionEnvironments;
use crate::environment_store::EnvVar;
use crate::request_model::RequestDoc;
use crate::secret_mask::{MIN_MASKED_SECRET, SecretSet};
use crate::send_record_request::templates;
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_substitution::{VarMap, unresolved};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};

/// The variable that holds the token.
pub const ACCESS_TOKEN: &str = "oauth_access_token";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OAuthGrant {
    /// The user signs in with the browser (with PKCE).
    #[default]
    AuthorizationCode,
    ClientCredentials,
}

/// Holds secrets, so it deliberately has no `Debug`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuthSettings {
    pub grant: OAuthGrant,
    pub authorization_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: String,
    /// Separated by spaces.
    pub scopes: String,
    pub(crate) refresh_token: String,
    /// Unix milliseconds; 0 = the server did not say.
    pub(crate) expires_at_ms: u64,
}

impl OAuthSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn can_refresh(&self) -> bool {
        !self.refresh_token.is_empty()
    }

    pub fn expires_at_ms(&self) -> Option<u64> {
        Some(self.expires_at_ms).filter(|at| *at > 0)
    }

    fn is_same_client(&self, other: &Self) -> bool {
        self.token_url.trim() == other.token_url.trim() && self.client_id == other.client_id
    }

    /// What decides which token requests get, for the approval of schedules: no secret in it.
    pub(crate) fn shape(&self) -> serde_json::Value {
        serde_json::json!([self.grant, self.authorization_url.trim(), self.token_url.trim(), self.client_id.trim(), self.scopes.trim()])
    }

    /// Filled in under names no variable of the environment has.
    pub(crate) fn add_secrets(&self, set: &mut SecretSet) {
        for (name, value) in [("oauth_client_secret", &self.client_secret), ("oauth_refresh_token", &self.refresh_token)] {
            if !value.is_empty() {
                set.add(name, value);
            }
        }
    }
}

/// Codes and secrets only travel encrypted, or stay on this machine.
pub(crate) fn endpoint(text: &str, what: &str) -> Result<Url> {
    let url = Url::parse(text.trim()).ok().with_context(|| format!("the {what} is not a valid URL"))?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    ensure!(url.scheme() == "https" || (url.scheme() == "http" && local), "the {what} must start with https://");
    ensure!(url.username().is_empty() && url.password().is_none() && url.fragment().is_none(), "the {what} must not hold a user name, a password or a #");
    Ok(url)
}

/// Whether a request (with what it inherits written out) carries the token.
pub(crate) fn uses_access_token(doc: &RequestDoc) -> bool {
    templates(doc).iter().any(|text| unresolved(text, &VarMap::new()).iter().any(|name| name == ACCESS_TOKEN))
}

impl TrustedCollection {
    pub fn oauth(&self, environment: &str) -> OAuthSettings {
        self.oauth_of(environment)
    }

    /// The user's edit. Other endpoints or another client end the old sign-in: its refresh token
    /// must not be sent to a server it was not made for.
    pub fn set_oauth(&mut self, environment: &str, settings: OAuthSettings) -> Result<()> {
        self.change_oauth(environment, |now| {
            let (refresh_token, expires_at_ms) = if now.is_same_client(&settings) { (std::mem::take(&mut now.refresh_token), now.expires_at_ms) } else { Default::default() };
            *now = OAuthSettings { refresh_token, expires_at_ms, ..settings };
        })
    }
}

/// What the token endpoint gave.
pub(crate) struct Tokens {
    pub access: String,
    pub refresh: Option<String>,
    pub expires_at_ms: u64,
}

/// `asked_with` are the settings the tokens were made for.
pub(crate) fn store_tokens(ws: &Workspace, collection: &str, environment: &str, tokens: Tokens, asked_with: &OAuthSettings) -> Result<()> {
    ensure!(tokens.access.chars().count() >= MIN_MASKED_SECRET, "the token is too short to be kept secret");
    let mut current = true;
    TrustedCollection::open(ws, collection)?.change_oauth(environment, |now| {
        // The user may have changed the settings meanwhile; tokens of the old ones are void.
        current = now.is_same_client(asked_with);
        if current {
            if tokens.refresh.is_some() && !now.refresh_token.is_empty() {
                Place { ws, collection: Some(collection), keeper: Keeper::Replaced }.keep_value("oauth_refresh_token", &now.refresh_token);
            }
            // A server that sends no new one keeps the old one valid.
            now.refresh_token = tokens.refresh.unwrap_or_else(|| std::mem::take(&mut now.refresh_token));
            now.expires_at_ms = tokens.expires_at_ms;
        }
    })?;
    ensure!(current, "the settings were changed meanwhile; get the token again");
    put_access_token(ws, collection, environment, tokens.access)
}

fn put_access_token(ws: &Workspace, collection: &str, environment: &str, value: String) -> Result<()> {
    let store = CollectionEnvironments::open(ws, collection)?;
    let _guard = store.lock()?;
    let mut env = store.load(environment)?;
    // The old one may still stand in an answer that comes later.
    for old in env.variables.iter().filter(|v| v.key.trim() == ACCESS_TOKEN && !v.value.is_empty()) {
        Place { ws, collection: Some(collection), keeper: Keeper::Replaced }.keep_value(ACCESS_TOKEN, &old.value);
    }
    env.variables.retain(|v| v.key.trim() != ACCESS_TOKEN);
    if !value.is_empty() {
        env.variables.push(EnvVar::new(ACCESS_TOKEN, value));
    }
    store.write(&env, None)
}

/// Forgets the tokens and keeps the settings.
pub fn forget_tokens(ws: &Workspace, collection: &str, environment: &str) -> Result<()> {
    put_access_token(ws, collection, environment, String::new())?;
    TrustedCollection::open(ws, collection)?.change_oauth(environment, |now| (now.refresh_token, now.expires_at_ms) = Default::default())
}
