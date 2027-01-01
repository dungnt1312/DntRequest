//! The OAuth 2 token of a request before it is sent. Without a stored one nothing is sent. Inside a
//! collection run nobody may be there, so nothing here ever opens a browser: an expired token is
//! renewed with the stored refresh token, and anything else is an error of that one request. A single
//! send uses the token as it is. The refresh token only goes to the token
//! endpoint of the trusted store, which no request, tool or workspace file can name.

use crate::app_paths::now_ms;
use crate::caller_policy::{Access, Caller};
use crate::oauth2_flow::OAuthScope;
use crate::oauth2_settings::{ACCESS_TOKEN, uses_access_token};
use crate::request_model::RequestDoc;
use crate::send_gateway_types::SendContext;
use crate::send_target::Target;
use crate::trusted_collection_store::TrustedCollection;
use anyhow::{Context, Result, bail, ensure};

const SIGN_IN: &str = "Only the user can get one, in the app: Auth section of the request > OAuth 2";

/// An error when `doc`, which has what it inherits written out, needs a token and there is none to send.
/// `true` when the token was renewed, so that the environment has to be read again.
pub(crate) fn ensure_token(ctx: &SendContext, target: &Target, collection: Option<&str>, environment: Option<&str>, doc: &RequestDoc, caller: Caller) -> Result<bool> {
    if !uses_access_token(doc) {
        return Ok(false);
    }
    let collection = collection.with_context(|| format!("there is no OAuth 2 token for this request: a token belongs to an environment of a collection, and the request belongs to no collection. {SIGN_IN}, for a request saved in a collection"))?;
    let env = target.environment.as_ref();
    // The policy step will say no; until then nothing is asked for on behalf of this caller.
    if env.is_some_and(|env| env.policy.access(caller, env.production) == Access::Deny) {
        return Ok(false);
    }
    let stored = env.is_some_and(|env| env.variables.iter().any(|v| v.key.trim() == ACCESS_TOKEN && v.enabled && !v.value.is_empty()));
    let place = environment.map_or_else(|| "this request, which is sent without an environment".to_string(), |name| format!("environment \"{name}\""));
    ensure!(stored, "there is no OAuth 2 token for {place}. {SIGN_IN}");
    let Some(run) = &ctx.run else { return Ok(false) };
    let environment = environment.context("no environment is selected")?;
    let settings = TrustedCollection::open(&ctx.workspace, collection)?.oauth(environment);
    if settings.expires_at_ms().is_none_or(|at| at > now_ms()) {
        return Ok(false);
    }
    if !settings.can_refresh() {
        bail!("the OAuth 2 token of {place} has expired, and there is no refresh token. {SIGN_IN}");
    }
    let scope = OAuthScope { log: ctx.log.clone(), caller, run_id: Some(run.id.clone()), ..OAuthScope::new(ctx.workspace.clone(), collection, environment) };
    scope.refresh(ctx.cancel.clone().unwrap_or_default()).with_context(|| format!("the OAuth 2 token of {place} has expired and could not be renewed"))?;
    Ok(true)
}
