//! OAuth 2 against a real local server: PKCE, the state check, client credentials, refresh, and
//! that tokens and client secrets are only ever in the vault.

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{Fixture, contains, path, run};
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::oauth2_flow::OAuthScope;
use req_core::oauth2_settings::{ACCESS_TOKEN, OAuthGrant, OAuthSettings, forget_tokens};
use req_core::request_model::{AuthConfig, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const CLIENT_SECRET: &str = "client-secret-77aa";
type Forms = Arc<Mutex<Vec<HashMap<String, String>>>>;

/// A token endpoint; `answer` gets the form fields.
fn token_server(answer: impl Fn(&HashMap<String, String>) -> (u16, Value) + Send + 'static) -> (String, Forms) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/token", server.server_addr().to_ip().unwrap().port());
    let forms = Forms::default();
    let seen = forms.clone();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let form: HashMap<String, String> = Url::parse(&format!("http://x/?{body}")).unwrap().query_pairs().into_owned().collect();
            let (status, json) = answer(&form);
            seen.lock().unwrap().push(form);
            let _ = request.respond(tiny_http::Response::from_string(json.to_string()).with_status_code(status));
        }
    });
    (url, forms)
}

fn fixture(grant: OAuthGrant, token_url: &str) -> (Fixture, OAuthScope) {
    let fixture = Fixture::new();
    fixture.shop_dev("http://127.0.0.1:9", 9);
    let mut settings = OAuthSettings::default();
    (settings.grant, settings.token_url, settings.client_id) = (grant, token_url.into(), "app-1".into());
    (settings.authorization_url, settings.client_secret, settings.scopes) = ("https://login.test/authorize?tenant=a".into(), CLIENT_SECRET.into(), "read write".into());
    fixture.trusted("shop").set_oauth("dev", settings).unwrap();
    let scope = OAuthScope::new(fixture.ws.clone(), "shop", "dev");
    (fixture, scope)
}

fn token(fixture: &Fixture) -> Option<EnvVar> {
    fixture.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == ACCESS_TOKEN)
}

fn go() -> Arc<AtomicBool> {
    Arc::default()
}

fn get(url: &str) -> (u16, String) {
    let response = reqwest::blocking::Client::builder().no_proxy().build().unwrap().get(url).send().unwrap();
    (response.status().as_u16(), response.text().unwrap())
}

fn assert_no_file_holds(dir: &std::path::Path, values: &[&str]) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            assert_no_file_holds(&entry.path(), values);
        } else {
            let bytes = std::fs::read(entry.path()).unwrap();
            assert!(!values.iter().any(|value| contains(&bytes, value)), "{}", entry.path().display());
        }
    }
}

#[test]
fn signing_in_uses_pkce_and_only_the_right_answer_counts() {
    let (url, forms) = token_server(|_| (200, json!({"access_token": "access-token-111", "refresh_token": "refresh-token-111", "token_type": "Bearer", "expires_in": 3600})));
    let (fixture, scope) = fixture(OAuthGrant::AuthorizationCode, &url);
    let sign_in = scope.start_sign_in().unwrap();
    let asked = Url::parse(&sign_in.url).unwrap();
    let query: HashMap<String, String> = asked.query_pairs().into_owned().collect();
    assert_eq!((asked.host_str(), query["tenant"].as_str(), query["response_type"].as_str(), query["client_id"].as_str(), query["scope"].as_str(), query["code_challenge_method"].as_str()), (Some("login.test"), "a", "code", "app-1", "read write", "S256"));
    assert!(!sign_in.url.contains(CLIENT_SECRET));
    let redirect = query["redirect_uri"].clone();
    assert!(redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/callback"));

    let waiting = std::thread::spawn(move || sign_in.finish(go()));
    // What any open web page could try.
    for wrong in [format!("{redirect}?code=evil&state=guess"), format!("{redirect}?code=evil"), redirect.replace("/callback", "/other")] {
        assert_eq!(get(&wrong).0, 404);
    }
    assert!(forms.lock().unwrap().is_empty() && !waiting.is_finished());
    let (status, page) = get(&format!("{redirect}?code=good-code&state={}", query["state"]));
    assert!(status == 200 && !page.contains("good-code"), "{page}");
    waiting.join().unwrap().unwrap();

    let form = forms.lock().unwrap()[0].clone();
    assert_eq!((form["grant_type"].as_str(), form["code"].as_str(), form["redirect_uri"].as_str(), form["client_secret"].as_str()), ("authorization_code", "good-code", redirect.as_str(), CLIENT_SECRET));
    assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes())), query["code_challenge"]);
    let kept = token(&fixture).unwrap();
    assert!(kept.secret && kept.value == "access-token-111");
    let settings = fixture.trusted("shop").oauth("dev");
    assert!(settings.can_refresh() && settings.expires_at_ms().is_some());
    assert_no_file_holds(&fixture.dir, &["access-token-111", "refresh-token-111", CLIENT_SECRET, "app-1"]);
}

#[test]
fn a_refused_or_cancelled_sign_in_says_so() {
    let (url, _) = token_server(|_| (200, json!({})));
    let (_fixture, scope) = fixture(OAuthGrant::AuthorizationCode, &url);
    let sign_in = scope.start_sign_in().unwrap();
    let query: HashMap<String, String> = Url::parse(&sign_in.url).unwrap().query_pairs().into_owned().collect();
    let (redirect, state) = (query["redirect_uri"].clone(), query["state"].clone());
    let waiting = std::thread::spawn(move || sign_in.finish(go()));
    get(&format!("{redirect}?error=access_denied&error_description=No+thanks&state={state}"));
    assert!(waiting.join().unwrap().unwrap_err().to_string().contains("No thanks"));

    let cancel = go();
    let sign_in = scope.start_sign_in().unwrap();
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(sign_in.finish(cancel).unwrap_err().to_string(), "Cancelled");
}

#[test]
fn client_credentials_then_refresh_then_forget() {
    let (url, forms) = token_server(|form| match form["grant_type"].as_str() {
        "client_credentials" => (200, json!({"access_token": "first-token-222", "refresh_token": "refresh-222"})),
        "refresh_token" if form["refresh_token"] == "refresh-222" => (200, json!({"access_token": "second-token-222", "expires_in": "60"})),
        _ => (400, json!({"error": "invalid_grant", "error_description": format!("bad {} for {}", form["refresh_token"], form["client_secret"])})),
    });
    let (fixture, scope) = fixture(OAuthGrant::ClientCredentials, &url);
    assert!(scope.start_sign_in().is_err() && scope.refresh(go()).is_err());
    scope.client_credentials(go()).unwrap();
    assert_eq!((token(&fixture).unwrap().value.as_str(), forms.lock().unwrap()[0]["scope"].as_str()), ("first-token-222", "read write"));
    scope.refresh(go()).unwrap();
    scope.refresh(go()).expect("the old refresh token stays when no new one comes");
    assert_eq!(token(&fixture).unwrap().value, "second-token-222");

    // Another token endpoint never gets the refresh token of the old one.
    let mut trusted = fixture.trusted("shop");
    let mut settings = trusted.oauth("dev");
    settings.token_url = "https://elsewhere.test/token".into();
    trusted.set_oauth("dev", settings).unwrap();
    assert!(!fixture.trusted("shop").oauth("dev").can_refresh());

    forget_tokens(&fixture.ws, "shop", "dev").unwrap();
    assert!(token(&fixture).is_none());
    assert_eq!(fixture.trusted("shop").oauth("dev").client_id, "app-1");
}

#[test]
fn errors_and_bad_settings_never_quote_a_secret() {
    let (url, _) = token_server(|form| (400, json!({"error": "invalid_client", "error_description": format!("unknown secret {}", form["client_secret"])})));
    let (fixture, scope) = fixture(OAuthGrant::ClientCredentials, &url);
    let error = scope.client_credentials(go()).unwrap_err().to_string();
    assert!(error.contains("{{oauth_client_secret}}") && !error.contains(CLIENT_SECRET), "{error}");
    let mut trusted = fixture.trusted("shop");
    for bad in ["http://login.test/token", "ftp://a.test", "https://user:hunter22@a.test/token", ""] {
        let mut settings = trusted.oauth("dev");
        settings.token_url = bad.into();
        trusted.set_oauth("dev", settings).unwrap();
        let error = scope.client_credentials(go()).unwrap_err().to_string();
        assert!(error.contains("token URL") && !error.contains("hunter22"), "{error}");
    }
}

#[test]
fn the_token_is_a_secret_like_any_other() {
    let (url, _) = token_server(|_| (200, json!({"access_token": "access-token-333"})));
    let (fixture, scope) = fixture(OAuthGrant::ClientCredentials, &url);
    scope.client_credentials(go()).unwrap();
    let (base, port, seen) = common::echo_server();
    let doc = RequestDoc { url: format!("{base}/me"), auth: AuthConfig::Oauth2, ..Default::default() };
    fixture.ws.write_request(&path("shop/me"), &doc).unwrap();
    assert!(fixture.file("shop/me.req.json").contains("\"oauth2\""));
    let ctx = SendContext::new(fixture.ws.clone(), Arc::new(|_| true));
    let blocked = send_saved(&ctx, &path("shop/me"), &doc, Some("dev"), Caller::Chat);
    assert!(matches!(blocked, SendOutcome::Blocked { .. }), "{blocked:?}");
    fixture.trusted("shop").set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    let SendOutcome::Sent { record, .. } = send_saved(&ctx, &path("shop/me"), &doc, Some("dev"), Caller::Chat) else { panic!() };
    assert!(seen.lock().unwrap()[0].contains("Bearer access-token-333"));
    let text = format!("{record:?}");
    assert!(text.contains("Bearer {{oauth_access_token}}") && !text.contains("access-token-333"), "{text}");

    // What the tools show of the environment and the item.
    let ctx = fixture.context(Caller::Chat);
    let shown = format!("{}{}", run(&ctx, "read_environment", json!({"collection": "shop", "environment": "dev"})), run(&ctx, "read_request", json!({"path": "shop/me"})));
    assert!(shown.contains(ACCESS_TOKEN) && shown.contains("oauth2"));
    for hidden in ["access-token-333", CLIENT_SECRET, "app-1", url.as_str()] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
}

#[test]
fn saving_and_renaming_an_environment_keeps_the_sign_in() {
    let (fixture, _) = fixture(OAuthGrant::ClientCredentials, "https://a.test/token");
    let store = fixture.environments("shop");
    store.save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("other", "value-1")], ..Default::default() }).unwrap();
    assert_eq!(fixture.trusted("shop").oauth("dev").client_id, "app-1");
    store.rename("dev", "stage").unwrap();
    assert_eq!(fixture.trusted("shop").oauth("stage").client_id, "app-1");
    assert!(fixture.trusted("shop").oauth("dev").is_default());
}
