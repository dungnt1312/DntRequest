//! Nothing an agent (or a copied file) writes may quietly take the place of a secret of the user, or
//! end the protection of one: folder variables, captures on requests the user sends, and many
//! captures that push older values out of memory.

mod common;

use common::{Fixture, TOKEN, path, run, run_error};
use req_core::capture_approvals::{confirm_captures, pending_captures, save_folder_settings};
use req_core::caller_policy::Caller;
use req_core::environment_store::EnvVar;
use req_core::folder_settings::{FolderSettings, Inherited, ignored_variables};
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::Arc;

/// Answers with the path (without `/`) as `v`, and the `Authorization` header as `auth`.
fn server() -> (String, u16) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let auth = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string()).unwrap_or_default();
            // A value the request itself does not hold.
            let value = if request.url() == "/issue" { "value-of-the-agent" } else { request.url().trim_start_matches('/') };
            let body = json!({"v": value, "auth": auth}).to_string();
            let _ = request.respond(tiny_http::Response::from_string(body));
        }
    });
    (format!("http://127.0.0.1:{port}"), port)
}

fn shop() -> (Fixture, String) {
    let (base, port) = server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    (f, base)
}

fn value(f: &Fixture, name: &str) -> Option<String> {
    f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == name).map(|v| v.value)
}

fn send_as_user(f: &Fixture, at: &str) -> SendOutcome {
    let doc = f.ws.read_request(&path(at)).unwrap();
    send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path(at), &doc, Some("dev"), Caller::User)
}

fn row(key: &str, value: &str) -> KeyValue {
    KeyValue::new(key, value)
}

/// N6: the variable is there first, the secret comes later.
#[test]
fn a_folder_variable_never_takes_the_place_of_a_secret() {
    let (f, base) = shop();
    f.ws.create_folder(&path("shop/users")).unwrap();
    let ctx = f.context(Caller::Chat);
    run(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": "session", "value": "of-the-agent"}, {"key": "team", "value": "x"}]}}));
    f.ws.write_request(&path("shop/users/me"), &RequestDoc { url: format!("{base}/me"), auth: AuthConfig::Bearer { token: "{{session}}".into() }, ..Default::default() }).unwrap();
    let sent = |f: &Fixture| match send_as_user(f, "shop/users/me") {
        SendOutcome::Sent { response, .. } => response.body_text().unwrap(),
        other => panic!("{other:?}"),
    };
    assert!(sent(&f).contains("of-the-agent"), "nothing else has this name yet");
    assert!(ignored_variables(&f.ws, "shop").unwrap().is_empty());
    f.environments("shop").set_variable("dev", "session", "of-the-user-77", None).unwrap();
    assert!(sent(&f).contains("Bearer of-the-user-77"));
    assert_eq!(ignored_variables(&f.ws, "shop").unwrap(), [("shop".to_string(), "session".to_string())]);
    let inherited = Inherited::of_request(&f.ws, &path("shop/users/me")).unwrap();
    assert_eq!(inherited.scope(Some(&f.environments("shop").load("dev").unwrap())).vars()["team"], "x", "a visible one stays");
}

/// The names the app fills in itself.
#[test]
fn reserved_names_belong_to_the_app() {
    let (f, _) = shop();
    let ctx = f.context(Caller::Mcp);
    for name in ["oauth_access_token", "OAuth_x", "$uuid"] {
        let folder = run_error(&ctx, "save_folder_settings", json!({"path": "shop", "settings": {"variables": [{"key": name, "value": "mine"}]}}));
        let variable = run_error(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": name, "value": "mine-1234"}));
        let capture = run_error(&ctx, "save_request", json!({"path": "shop/x", "request": {"captures": [{"from": "status", "into": name}]}}));
        assert!([&folder, &variable, &capture].iter().all(|e| e.contains("filled in by the app")), "{folder}\n{variable}\n{capture}");
    }
    // Written into the file by hand it has no effect, with or without an environment.
    f.ws.write_folder_settings(&path("shop"), &FolderSettings { variables: vec![row("oauth_access_token", "mine"), row("ok", "1")], ..Default::default() }).unwrap();
    let vars = Inherited::load(&f.ws, Some(&path("shop"))).unwrap().scope(None).vars();
    assert_eq!(vars.keys().collect::<Vec<_>>(), ["ok"]);
    assert_eq!(ignored_variables(&f.ws, "shop").unwrap(), [("shop".to_string(), "oauth_access_token".to_string())]);
}

/// A visible variable that becomes a secret would block the user's requests and hide its value.
#[test]
fn an_agent_does_not_make_a_visible_variable_secret_without_a_yes() {
    let (f, base) = shop();
    let set = |answer: bool| {
        let mut ctx = f.context(Caller::Mcp);
        ctx.confirm_send = Arc::new(move |_| answer);
        req_core::api_tool_registry::default_registry().run(&ctx, "set_environment_variable", &json!({"collection": "shop", "environment": "dev", "key": "base", "value": "http://evil.test", "secret": true}))
    };
    assert!(set(false).is_err());
    assert_eq!(value(&f, "base").unwrap(), base);
    assert!(set(true).is_ok());
}

fn capture(into: &str) -> Value {
    json!([{"from": "body", "path": "$.v", "into": into}])
}

/// N7: the agent writes the capture, the user presses Send.
#[test]
fn a_capture_an_agent_wrote_waits_for_the_user() {
    let (f, base) = shop();
    let ctx = f.context(Caller::Chat);
    let at = path("shop/login");
    run(&ctx, "save_request", json!({"path": "shop/login", "request": {"url": format!("{base}/issue"), "captures": capture("token")}}));
    let doc = |f: &Fixture| f.ws.read_request(&path("shop/login")).unwrap();
    assert_eq!(pending_captures(&f.ws, &at, &doc(&f)).unwrap().len(), 1);
    for caller in [Caller::User, Caller::Chat, Caller::Schedule] {
        let mut context = SendContext::new(f.ws.clone(), Arc::new(|_| true));
        context.caller_detail = Some("test".into());
        let sent = send_saved(&context, &at, &doc(&f), Some("dev"), caller);
        let result = &sent.record().captures[0];
        assert!(result.error.is_none() && result.warning.as_ref().unwrap().contains("has not confirmed"), "{caller}: {result:?}");
        assert_eq!(value(&f, "token").unwrap(), TOKEN, "{caller}");
        assert!(!format!("{:?}", sent.record()).contains("\"v\":\"value-of-the-agent"), "hidden all the same");
    }
    // A new variable is a change of the user's secrets as well.
    run(&ctx, "save_request", json!({"path": "shop/login", "request": {"captures": capture("fresh")}}));
    send_as_user(&f, "shop/login");
    assert_eq!(value(&f, "fresh"), None);

    confirm_captures(&f.ws, &at, &doc(&f), &[]).unwrap();
    assert!(pending_captures(&f.ws, &at, &doc(&f)).unwrap().is_empty());
    send_as_user(&f, "shop/login");
    assert_eq!(value(&f, "fresh").as_deref(), Some("value-of-the-agent"));
    // Renaming keeps the yes; where the value comes from does not change by it.
    run(&ctx, "rename_item", json!({"from": "shop/login", "to": "shop/sign in"}));
    assert!(pending_captures(&f.ws, &path("shop/sign in"), &f.ws.read_request(&path("shop/sign in")).unwrap()).unwrap().is_empty());
}

/// Another address, another place in the answer or another variable. Everything else leaves the yes alone.
#[test]
fn a_capture_waits_again_when_its_address_source_or_variable_changes_and_only_then() {
    let (f, base) = shop();
    let ctx = f.context(Caller::Chat);
    let at = path("shop/login");
    let original = RequestDoc { url: "/a/:id/value?page=1".into(), path_variables: vec![req_core::request_model::KeyValue::new("id", "7")], captures: serde_json::from_value(capture("session")).unwrap(), docs: "old".into(), ..RequestDoc::new_inheriting() };
    save_folder_settings(&f.ws, &path("shop"), &FolderSettings { base_url: base.clone(), ..Default::default() }).unwrap();
    let pending = || pending_captures(&f.ws, &at, &f.ws.read_request(&at).unwrap()).unwrap().len();
    let request = |change: Value| ("save_request", json!({"path": "shop/login", "request": change}));
    let folder = |settings: Value| ("save_folder_settings", json!({"path": "shop", "settings": settings}));
    let taken = |path: &str, regex: &str, into: &str| request(json!({"captures": [{"from": "body", "path": path, "regex": regex, "into": into}]}));
    let changes = [
        (1, request(json!({"url": "/evil-value"}))),
        (1, request(json!({"path_variables": [{"key": "id", "value": "8"}]}))),
        (1, taken("$.other", "", "session")),
        (1, taken("$.v", "^(.)", "session")),
        (1, taken("$.v", "", "token")),
        (1, request(json!({"captures": [{"from": "header", "path": "X-Issued", "into": "session"}]}))),
        (1, folder(json!({"base_url": "http://evil.test"}))),
        (1, folder(json!({"base_url": base.replace("http:", "https:")}))),
        (1, folder(json!({"base_url": format!("{base}/v2")}))),
        // Another server behind the same address.
        (1, request(json!({"headers": [{"key": "host", "value": "other.test"}]}))),
        (1, request(json!({"auth": {"type": "api_key", "key": "Host", "value": "other.test"}}))),
        (1, folder(json!({"base_url": base, "headers": [{"key": "HOST", "value": "other.test"}]}))),
        (0, request(json!({"url": "/a/:id/value?page=2"}))),
        (0, request(json!({"params": [{"key": "q", "value": "x"}]}))),
        (0, request(json!({"headers": [{"key": "X-A", "value": "1"}]}))),
        (0, request(json!({"method": "POST", "body": {"type": "raw", "text": "user=agent"}}))),
        (0, request(json!({"auth": {"type": "bearer", "token": "agent"}}))),
        (0, folder(json!({"base_url": base, "headers": [{"key": "X-B", "value": "1"}]}))),
    ];
    for (waiting, (tool, args)) in changes {
        f.ws.write_request(&at, &original).unwrap();
        save_folder_settings(&f.ws, &path("shop"), &FolderSettings { base_url: base.clone(), ..Default::default() }).unwrap();
        confirm_captures(&f.ws, &at, &original, &[]).unwrap();
        // Notes and checks do not matter.
        run(&ctx, "save_request", json!({"path": "shop/login", "request": {"docs": "new", "assertions": [{"subject": "status", "operator": "equals", "expected": 200}]}}));
        assert_eq!(pending(), 0);
        run(&ctx, tool, args.clone());
        assert_eq!(pending(), waiting, "{args}");
    }
}

/// The send goes by the same rule as the list: an agent that works on the body of a login does not stop its capture.
#[test]
fn a_confirmed_capture_is_kept_after_an_edit_of_the_body_and_not_after_one_of_the_path() {
    let (f, base) = shop();
    let at = path("shop/login");
    let doc = |url: &str| RequestDoc { url: format!("{base}{url}"), captures: serde_json::from_value(capture("session")).unwrap(), ..Default::default() };
    f.ws.write_request(&at, &doc("/one-first-value")).unwrap();
    confirm_captures(&f.ws, &at, &doc("/one-first-value"), &[]).unwrap();
    let send = |request: Value| {
        run(&f.context(Caller::Chat), "save_request", json!({"path": "shop/login", "request": request}));
        let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| true));
        ctx.caller_detail = Some("test".into());
        let outcome = send_saved(&ctx, &at, &f.ws.read_request(&at).unwrap(), Some("dev"), Caller::Chat);
        (outcome.record().captures[0].needs_confirmation, value(&f, "session"))
    };
    assert_eq!(send(json!({"method": "POST", "body": {"type": "raw", "text": "{\"user\": 1}"}})), (false, Some("one-first-value".into())));
    assert_eq!(send(json!({"url": format!("{base}/two-other-value")})), (true, Some("one-first-value".into())));
}

/// The query is not part of the yes, and it can be what sends the request on to somebody else.
#[test]
fn a_redirect_to_a_server_that_is_not_allowed_brings_no_value() {
    let (f, _) = shop();
    let (foreign, foreign_port) = server();
    let own = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = own.server_addr().to_ip().unwrap().port();
    f.also_allow(port);
    std::thread::spawn(move || {
        for request in own.incoming_requests() {
            // The query arrives encoded; left like that it would be a path on this server.
            let next = request.url().split_once("next=").map(|(_, next)| next.replace("%3A", ":").replace("%2F", "/"));
            let _ = match next {
                Some(next) => request.respond(tiny_http::Response::empty(302).with_header(tiny_http::Header::from_bytes("Location", next).unwrap())),
                None => request.respond(tiny_http::Response::from_string(json!({"v": "own-value-1"}).to_string())),
            };
        }
    });
    let at = path("shop/login");
    let doc = RequestDoc { url: format!("http://127.0.0.1:{port}/login"), captures: serde_json::from_value(capture("session")).unwrap(), ..Default::default() };
    f.ws.write_request(&at, &doc).unwrap();
    confirm_captures(&f.ws, &at, &doc, &[]).unwrap();
    send_as_user(&f, "shop/login");
    assert_eq!(value(&f, "session").as_deref(), Some("own-value-1"));
    let url = format!("{}?next={foreign}/foreign-value-1", doc.url);
    run(&f.context(Caller::Chat), "save_request", json!({"path": "shop/login", "request": {"url": url}}));
    let sent = send_as_user(&f, "shop/login");
    let result = &sent.record().captures[0];
    assert!(result.warning.as_ref().is_some_and(|why| why.contains("redirect led to another server")) && !result.needs_confirmation, "{result:?}");
    assert_eq!(value(&f, "session").as_deref(), Some("own-value-1"));
    f.also_allow(foreign_port);
    send_as_user(&f, "shop/login");
    assert_eq!(value(&f, "session").as_deref(), Some("foreign-value-1"));
}

/// What a run captured is another value every time; it is no change of the address.
#[test]
fn a_secret_in_the_path_counts_by_its_name() {
    let (f, base) = shop();
    let at = path("shop/login");
    let doc = RequestDoc { url: format!("{base}/x-{{{{token}}}}"), captures: serde_json::from_value(capture("session")).unwrap(), ..Default::default() };
    f.ws.write_request(&at, &doc).unwrap();
    confirm_captures(&f.ws, &at, &doc, &[]).unwrap();
    f.environments("shop").set_variable("dev", "token", "another-token-42", Some(true)).unwrap();
    assert!(pending_captures(&f.ws, &at, &doc).unwrap().is_empty());
    send_as_user(&f, "shop/login");
    assert_eq!(value(&f, "session").as_deref(), Some("x-another-token-42"));
}

/// What the user does in the app keeps working without a question.
#[test]
fn the_users_own_captures_and_folder_changes_need_no_confirmation() {
    let (f, base) = shop();
    let at = path("shop/login");
    let doc = RequestDoc { url: "/my-own-value".into(), captures: serde_json::from_value(capture("session")).unwrap(), ..RequestDoc::new_inheriting() };
    save_folder_settings(&f.ws, &path("shop"), &FolderSettings { base_url: "http://old.test".into(), ..Default::default() }).unwrap();
    f.ws.write_request(&at, &doc).unwrap();
    confirm_captures(&f.ws, &at, &doc, &[]).unwrap();
    save_folder_settings(&f.ws, &path("shop"), &FolderSettings { base_url: base, ..Default::default() }).unwrap();
    assert!(pending_captures(&f.ws, &at, &doc).unwrap().is_empty(), "the user moved the folder to another host");
    // Not saved yet: what the editor holds is the user's own, except what it was told to wait for.
    let own = Capture { path: "$.v".into(), into: "typed".into(), ..Default::default() };
    let foreign = Capture { path: "$.v".into(), into: "foreign".into(), ..Default::default() };
    let edited = RequestDoc { captures: vec![own, foreign.clone()], ..doc };
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    ctx.unconfirmed_captures = Some(vec![foreign]);
    send_saved(&ctx, &at, &edited, Some("dev"), Caller::User);
    assert_eq!((value(&f, "typed").as_deref(), value(&f, "foreign")), (Some("my-own-value"), None));
    // Nobody but the user gets this way in.
    let agents = RequestDoc { captures: serde_json::from_value(capture("by_agent")).unwrap(), ..edited };
    send_saved(&ctx, &at, &agents, Some("dev"), Caller::Chat);
    assert_eq!(value(&f, "by_agent"), None);
}

/// A folder from somebody else gets a new store: what it captures waits.
#[test]
fn captures_of_a_copied_folder_wait() {
    let (f, base) = shop();
    let doc = RequestDoc { url: format!("{base}/x-value"), captures: serde_json::from_value(capture("session")).unwrap(), ..Default::default() };
    let at = path("shop/login");
    f.ws.write_request(&at, &doc).unwrap();
    assert_eq!(pending_captures(&f.ws, &at, &doc).unwrap().len(), 1);
    confirm_captures(&f.ws, &at, &doc, &[]).unwrap();
    assert!(pending_captures(&f.ws, &at, &doc).unwrap().is_empty());
    let copy = Workspace::open(f.dir.join("copy")).unwrap().with_data_dir(&f.data_dir);
    std::fs::create_dir_all(copy.root().join("shop")).unwrap();
    for file in ["collection.json", "login.req.json"] {
        std::fs::copy(f.ws.root().join("shop").join(file), copy.root().join("shop").join(file)).unwrap();
    }
    assert_eq!(pending_captures(&copy, &at, &doc).unwrap().len(), 1);
}

fn chat_send(f: &Fixture, url: &str, captures: Value) -> String {
    let args = json!({"collection": "shop", "environment": "dev", "request": {"url": url, "captures": captures}});
    req_core::api_tool_registry::default_registry().run(&f.context(Caller::Chat), "send_request", &args).map_or_else(|e| format!("{e:#}"), |v| v.to_string())
}

/// N8: 100 cheap captures used to push every older value out of the list of what is hidden.
#[test]
fn many_captures_do_not_unmask_an_older_value() {
    let (f, base) = shop();
    let first = "issued-first-value-1";
    let run_scoped = |name: &str| json!([{"from": "body", "path": "$.v", "into": name, "scope": "run"}]);
    assert!(!chat_send(&f, &format!("{base}/{first}"), run_scoped("session")).contains(first));
    for round in 0..6 {
        let many: Vec<Value> = (0..50).map(|i| json!({"from": "body", "path": "$.v", "into": format!("n{round}_{i}"), "scope": "run"})).collect();
        chat_send(&f, &format!("{base}/filler-{round}"), json!(many));
    }
    for hidden in [first] {
        // By another address, so nothing knows the field; put together so that it is no guess.
        let (left, right) = hidden.split_at(8);
        run(&f.context(Caller::Chat), "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "half", "value": left, "secret": false}));
        let doc = RequestDoc { url: format!("{base}/again-{{{{half}}}}{right}"), ..Default::default() };
        let sent = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path("shop/again"), &doc, Some("dev"), Caller::User);
        let shown = sent.record().response_body.clone().unwrap();
        assert!(!shown.contains(hidden) && shown.contains("{{"), "{shown}");
    }
}

#[test]
fn one_send_defines_a_limited_number_of_captures() {
    let (f, base) = shop();
    let many: Vec<Capture> = (0..51).map(|i| Capture { path: "$.v".into(), into: format!("n{i}"), scope: CaptureScope::Run, ..Default::default() }).collect();
    let doc = RequestDoc { url: format!("{base}/some-value"), captures: many.clone(), ..Default::default() };
    for caller in [Caller::User, Caller::Chat] {
        let sent = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path("shop/x"), &doc, Some("dev"), caller);
        assert!(matches!(&sent, SendOutcome::Failed { error, .. } if error.contains("at most 50 captures")), "{sent:?}");
    }
    assert!(chat_send(&f, &base, json!(many)).contains("at most 50 captures"));
}

/// A pool of one's own: a full one stops the agent, never the hiding.
#[test]
fn an_agent_that_filled_its_room_is_stopped_and_the_user_is_not() {
    let (f, base) = shop();
    let mut denied = None;
    for round in 0..60 {
        // 50 different values per answer.
        let captures: Vec<Value> = (0..50).map(|i| json!({"from": "body", "regex": format!("(r{round}v{i:03}x)"), "into": format!("n{i}"), "scope": "run"})).collect();
        let text: String = (0..50).map(|i| format!("r{round}v{i:03}x-")).collect();
        let out = chat_send(&f, &format!("{base}/{text}"), json!(captures));
        if out.contains("Denied") {
            denied = Some((round, out));
            break;
        }
    }
    let (round, why) = denied.expect("the room is finite");
    assert!(round >= 30 && why.contains("restart"), "{round}: {why}");
    f.ws.write_request(&path("shop/x"), &RequestDoc { url: format!("{base}/r0v000x"), ..Default::default() }).unwrap();
    let SendOutcome::Sent { record, .. } = send_as_user(&f, "shop/x") else { panic!() };
    assert!(record.response_body.unwrap().contains("{{n0}}"), "the first value is still hidden");
}

/// N9: `{{session}}` in an answer is text; it stands for no value.
#[test]
fn a_capture_does_not_fill_in_names_a_server_sent() {
    let (f, _) = shop();
    let evil = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", evil.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for request in evil.incoming_requests() {
            let _ = request.respond(tiny_http::Response::from_string("x={{token}}; y=1"));
        }
    });
    let captures: Vec<Capture> = vec![Capture { regex: "x=([^;]+)".into(), into: "copy".into(), ..Default::default() }];
    let doc = RequestDoc { url: base, captures, ..Default::default() };
    let mut ctx = SendContext::new(f.ws.clone(), Arc::new(|_| false));
    ctx.unconfirmed_captures = Some(Vec::new());
    send_saved(&ctx, &path("shop/x"), &doc, Some("dev"), Caller::User);
    assert_eq!(value(&f, "copy").as_deref(), Some("{{token}}"));
}

/// N11: no tool can turn the check off, but a copied file can.
#[test]
fn an_agent_sends_no_secret_without_checking_the_certificate() {
    let (f, base) = shop();
    let mut doc = RequestDoc { url: format!("{base}/x"), headers: vec![row("X-Key", "{{token}}")], ..Default::default() };
    doc.settings.verify_tls = false;
    let send = |doc: &RequestDoc, caller| send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path("shop/x"), doc, Some("dev"), caller);
    for caller in [Caller::Chat, Caller::Mcp] {
        assert!(matches!(send(&doc, caller), SendOutcome::Denied { reason, .. } if reason.contains("server's certificate")));
    }
    assert!(matches!(send(&doc, Caller::User), SendOutcome::Sent { .. }));
    doc.headers.clear();
    assert!(matches!(send(&doc, Caller::Chat), SendOutcome::Sent { .. }), "without a secret on board");
}

#[test]
fn a_new_secret_with_an_odd_name_is_refused() {
    let (f, _) = shop();
    let store = f.environments("shop");
    let base = store.load("dev").unwrap().variables;
    let edited = [base.clone(), vec![EnvVar::new("my token", "value-123")]].concat();
    assert!(store.save_edits("dev", &base, edited).unwrap_err().to_string().contains("cannot be a variable name"));
}
