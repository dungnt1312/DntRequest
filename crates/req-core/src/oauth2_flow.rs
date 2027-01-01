//! Getting an OAuth 2 token for an environment: authorization code with PKCE, client credentials,
//! refresh. Only the app's own buttons call this, and `oauth2_run_token` the refresh; no tool does.
//! Tokens go straight into the vault and are never returned.

use crate::app_paths::now_ms;
use crate::caller_policy::Caller;
use crate::host_certificates::HostCertificates;
use crate::http_request_sender::{ResolvedRequest, SendOptions, send_request_with};
use crate::oauth2_redirect_listener::RedirectListener;
use crate::oauth2_token_log::log_token_request;
use crate::oauth2_settings::{OAuthGrant, OAuthSettings, Tokens, endpoint, store_tokens};
use crate::request_log_store::RequestLog;
use crate::request_settings::RequestSettings;
use crate::secret_mask::SecretSet;
use crate::trusted_collection_store::TrustedCollection;
use crate::url_query_codec::encode_pairs;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);

/// Whose token it is, and who asks for it.
#[derive(Clone)]
pub struct OAuthScope {
    pub workspace: Workspace,
    pub collection: String,
    pub environment: String,
    /// Every token request gets a row here.
    pub log: Option<Arc<RequestLog>>,
    pub(crate) caller: Caller,
    /// The collection run that needs the token.
    pub(crate) run_id: Option<String>,
}

/// A sign-in that waits for the browser.
pub struct SignIn {
    /// For the system browser; holds no secret.
    pub url: String,
    scope: OAuthScope,
    settings: OAuthSettings,
    listener: RedirectListener,
    state: String,
    verifier: String,
}

fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

impl OAuthScope {
    /// For the user's own clicks.
    pub fn new(workspace: Workspace, collection: impl Into<String>, environment: impl Into<String>) -> Self {
        Self { workspace, collection: collection.into(), environment: environment.into(), log: None, caller: Caller::User, run_id: None }
    }

    fn settings(&self) -> Result<OAuthSettings> {
        let settings = TrustedCollection::open(&self.workspace, &self.collection)?.oauth(&self.environment);
        ensure!(!settings.client_id.trim().is_empty(), "enter the client ID first");
        endpoint(&settings.token_url, "token URL")?;
        Ok(settings)
    }

    /// Opens the local listener; the caller shows `url` in the browser, then calls `finish`.
    pub fn start_sign_in(&self) -> Result<SignIn> {
        let settings = self.settings()?;
        ensure!(settings.grant == OAuthGrant::AuthorizationCode, "this environment signs in without a browser");
        let mut url = endpoint(&settings.authorization_url, "authorization URL")?;
        let (state, verifier, listener) = (random()?, random()?, RedirectListener::open()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut query = url.query_pairs_mut();
        query.append_pair("response_type", "code").append_pair("client_id", settings.client_id.trim()).append_pair("redirect_uri", &listener.redirect_uri);
        query.append_pair("state", &state).append_pair("code_challenge", &challenge).append_pair("code_challenge_method", "S256");
        if !settings.scopes.trim().is_empty() {
            query.append_pair("scope", settings.scopes.trim());
        }
        drop(query);
        Ok(SignIn { url: url.into(), scope: self.clone(), settings, listener, state, verifier })
    }

    pub fn client_credentials(&self, cancel: Arc<AtomicBool>) -> Result<()> {
        let settings = self.settings()?;
        ensure!(!settings.client_secret.is_empty(), "enter the client secret first");
        let mut fields = vec![("grant_type", "client_credentials".to_string())];
        if !settings.scopes.trim().is_empty() {
            fields.push(("scope", settings.scopes.trim().to_string()));
        }
        self.request_tokens(&settings, fields, cancel)
    }

    pub fn refresh(&self, cancel: Arc<AtomicBool>) -> Result<()> {
        let settings = self.settings()?;
        ensure!(settings.can_refresh(), "there is no refresh token; sign in again");
        self.request_tokens(&settings, vec![("grant_type", "refresh_token".into()), ("refresh_token", settings.refresh_token.clone())], cancel)
    }

    /// A renewal in a run of an agent or a schedule shows no certificate they have no leave for.
    fn certificates(&self) -> Result<HostCertificates> {
        let all = HostCertificates::load(self.workspace.data_dir())?;
        Ok(if self.caller == Caller::User { all } else { all.for_agents() })
    }

    fn request_tokens(&self, settings: &OAuthSettings, fields: Vec<(&str, String)>, cancel: Arc<AtomicBool>) -> Result<()> {
        let mut mask = SecretSet::default();
        settings.add_secrets(&mut mask);
        for (name, value) in fields.iter().filter(|(name, _)| matches!(*name, "code" | "code_verifier" | "refresh_token")) {
            mask.add(name, value);
        }
        let mut pairs: Vec<(String, String)> = fields.into_iter().map(|(name, value)| (name.to_string(), value)).collect();
        pairs.push(("client_id".into(), settings.client_id.trim().into()));
        if !settings.client_secret.is_empty() {
            pairs.push(("client_secret".into(), settings.client_secret.clone()));
        }
        let headers = vec![("Content-Type".to_string(), "application/x-www-form-urlencoded".to_string()), ("Accept".to_string(), "application/json".to_string())];
        // A redirect would carry the secrets to a server the user did not name.
        let request = ResolvedRequest {
            method: "POST".into(),
            url: endpoint(&settings.token_url, "token URL")?.into(),
            headers,
            body: Some(encode_pairs(&pairs).into_bytes().into()),
            unresolved: Vec::new(),
            settings: RequestSettings { follow_redirects: false, cookies: false, ..Default::default() },
        };
        let options = SendOptions { cancel: Some(cancel), certificates: self.certificates()?, ..Default::default() };
        let result = send_request_with(&request, TOKEN_TIMEOUT, &options).map_err(|e| anyhow!("{}", mask.mask(&format!("{e:#}"))));
        log_token_request(self, &request.url, &result);
        let response = result?;
        let answer: Value = serde_json::from_slice(&response.body).unwrap_or_default();
        if let Some(error) = answer["error"].as_str() {
            let text = answer["error_description"].as_str().map_or(error.to_string(), |more| format!("{error}: {more}"));
            bail!("the token endpoint refused: {}", mask.mask(&text).chars().filter(|c| !c.is_control()).take(300).collect::<String>());
        }
        ensure!((200..300).contains(&response.status), "the token endpoint answered {} {}", response.status, response.status_text);
        let access = answer["access_token"].as_str().filter(|t| !t.is_empty()).context("the token endpoint gave no access token")?;
        let kind = answer["token_type"].as_str().unwrap_or("bearer");
        ensure!(kind.eq_ignore_ascii_case("bearer"), "only bearer tokens are supported");
        let seconds = answer["expires_in"].as_u64().or_else(|| answer["expires_in"].as_str()?.parse().ok());
        let tokens = Tokens { access: access.to_string(), refresh: answer["refresh_token"].as_str().filter(|t| !t.is_empty()).map(String::from), expires_at_ms: seconds.map_or(0, |s| now_ms().saturating_add(s.saturating_mul(1000))) };
        store_tokens(&self.workspace, &self.collection, &self.environment, tokens, settings)
    }
}

impl SignIn {
    /// Blocks until the browser came back, then trades the code for tokens.
    pub fn finish(self, cancel: Arc<AtomicBool>) -> Result<()> {
        let redirect_uri = self.listener.redirect_uri.clone();
        let code = self.listener.wait_for_code(&self.state, SIGN_IN_TIMEOUT, &cancel)?;
        let fields = vec![("grant_type", "authorization_code".to_string()), ("code", code), ("redirect_uri", redirect_uri), ("code_verifier", self.verifier)];
        self.scope.request_tokens(&self.settings, fields, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::OAuthScope;
    use crate::caller_policy::Caller;
    use crate::host_certificates::{HostCertificate, HostCertificates};
    use crate::workspace_store::Workspace;
    use reqwest::Url;

    /// N10: a token renewed in an agent's run is the agent's request.
    #[test]
    fn a_renewal_for_an_agent_shows_no_certificate_without_leave() {
        let dir = std::env::temp_dir().join(format!("req-oauth-certificate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (ws, data) = (Workspace::open(dir.join("w")).unwrap().with_data_dir(dir.join("data")), dir.join("data"));
        std::fs::create_dir_all(&data).unwrap();
        let key = rcgen::generate_simple_self_signed(vec!["client".into()]).unwrap();
        let file = |name: &str, text: String| {
            std::fs::write(dir.join(name), text).unwrap();
            dir.join(name).to_string_lossy().into_owned()
        };
        let entry = HostCertificate { host: "login.test".into(), cert_file: file("client.pem", key.cert.pem()), key_file: file("client.key", key.key_pair.serialize_pem()), ..Default::default() };
        HostCertificates::save(&data, entry).unwrap();
        let url = Url::parse("https://login.test/token").unwrap();
        let mut scope = OAuthScope::new(ws, "shop", "dev");
        for (caller, shown) in [(Caller::User, true), (Caller::Chat, false), (Caller::Mcp, false), (Caller::Schedule, false)] {
            scope.caller = caller;
            assert_eq!(scope.certificates().unwrap().client_certificate_for(&url).is_some(), shown, "{caller}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
