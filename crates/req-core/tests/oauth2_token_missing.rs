//! A request that needs the OAuth 2 token of an environment that has none, against a real local
//! server: nothing is sent, whoever asks, and the refusal says who can get the token.

mod common;

use common::{Fixture, echo_server, path, run_error};
use req_core::caller_policy::Caller;
use req_core::environment_store::EnvVar;
use req_core::folder_settings::FolderSettings;
use req_core::oauth2_settings::ACCESS_TOKEN;
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send, send_saved};
use req_core::sent_echo::send_for_user;
use serde_json::json;
use std::sync::Arc;

const TOKEN_VALUE: &str = "access-token-4411";
const CALLERS: [Caller; 4] = [Caller::User, Caller::Chat, Caller::Mcp, Caller::Schedule];

fn oauth(url: String) -> RequestDoc {
    RequestDoc { url, auth: AuthConfig::Oauth2, ..Default::default() }
}

fn context(fixture: &Fixture) -> SendContext {
    SendContext::new(fixture.ws.clone(), Arc::new(|_| true))
}

/// The error of a send that did not happen; its record shows no placeholder as if it had been sent.
fn refusal(outcome: SendOutcome) -> String {
    let SendOutcome::Failed { error, record } = outcome else { panic!("{outcome:?}") };
    assert!(record.unresolved.is_empty() && !format!("{record:?}").contains("Bearer"), "{record:?}");
    error
}

#[test]
fn an_inline_request_without_a_collection_is_refused() {
    let (base, _, seen) = echo_server();
    let fixture = Fixture::new();
    for caller in [Caller::Chat, Caller::Mcp] {
        let error = run_error(&fixture.context(caller), "send_request", json!({"request": {"url": format!("{base}/bearer"), "auth": {"type": "oauth2"}}}));
        assert!(error.contains("belongs to no collection") && error.contains("Only the user can get one, in the app"), "{error}");
    }
    for caller in CALLERS {
        let error = refusal(send(&context(&fixture), &oauth(format!("{base}/bearer")), None, None, caller));
        assert!(error.contains("belongs to no collection"), "{error}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn an_environment_without_a_token_is_refused_for_every_caller() {
    let (base, port, seen) = echo_server();
    let fixture = Fixture::new();
    fixture.shop_dev(&base, port);
    let doc = oauth("{{base}}/me".into());
    fixture.ws.write_request(&path("shop/me"), &doc).unwrap();
    for caller in CALLERS {
        let error = refusal(send_saved(&context(&fixture), &path("shop/me"), &doc, Some("dev"), caller));
        assert!(error.contains("no OAuth 2 token for environment \"dev\"") && error.contains("in the app"), "{error}");
    }
    let error = run_error(&fixture.context(Caller::Mcp), "send_request", json!({"path": "shop/me", "environment": "dev"}));
    assert!(error.contains("no OAuth 2 token for environment \"dev\"") && error.contains("Only the user can get one"), "{error}");
    let (outcome, echo) = send_for_user(&context(&fixture), Some(&path("shop/me")), &doc, Some("dev"));
    assert!(refusal(outcome).contains("OAuth 2") && echo.is_none());
    let without = oauth(format!("{base}/me"));
    assert!(refusal(send_saved(&context(&fixture), &path("shop/me"), &without, None, Caller::User)).contains("without an environment"));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn an_inherited_or_hand_written_token_counts_too() {
    let (base, port, seen) = echo_server();
    let fixture = Fixture::new();
    fixture.shop_dev(&base, port);
    let written = RequestDoc { url: "{{base}}/me".into(), headers: vec![KeyValue::new("Authorization", "Bearer {{oauth_access_token}}")], ..Default::default() };
    assert!(refusal(send_saved(&context(&fixture), &path("shop/me"), &written, Some("dev"), Caller::User)).contains("OAuth 2"));
    fixture.ws.write_folder_settings(&path("shop"), &FolderSettings { auth: AuthConfig::Oauth2, ..Default::default() }).unwrap();
    let inheriting = RequestDoc { url: "{{base}}/me".into(), auth: AuthConfig::Inherit, ..Default::default() };
    assert!(refusal(send_saved(&context(&fixture), &path("shop/me"), &inheriting, Some("dev"), Caller::User)).contains("OAuth 2"));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn with_a_token_the_request_is_sent() {
    let (base, port, seen) = echo_server();
    let fixture = Fixture::new();
    fixture.shop_dev(&base, port);
    let store = fixture.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new(ACCESS_TOKEN, TOKEN_VALUE));
    store.save(&dev).unwrap();
    for caller in CALLERS {
        let outcome = send_saved(&context(&fixture), &path("shop/me"), &oauth("{{base}}/me".into()), Some("dev"), caller);
        assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    }
    let seen = seen.lock().unwrap();
    assert!(seen.len() == CALLERS.len() && seen.iter().all(|got| got.contains(&format!("Bearer {TOKEN_VALUE}"))), "{seen:?}");
}
