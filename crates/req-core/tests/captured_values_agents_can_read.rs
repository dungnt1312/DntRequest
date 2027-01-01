//! A captured value that equals ordinary text (the host of the API) is no secret, and one that was kept as a secret before
//! does not turn the user's own requests into guesses. What an agent writes into a call is refused and counted as ever.

mod common;

use common::{Fixture, contains, path};
use req_core::agent_approval_settings::AgentApprovals;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_server::{McpServerHandle, McpServerOptions, start_mcp_server};
use req_core::request_assertions::Assertion;
use req_core::request_captures::Capture;
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::secret_guess_guard::{GUESS_REFUSED, is_locked, unlock_agents};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use serde_json::{Value, json};
use std::sync::Arc;

const LOGIN: &str = "login-token-5d41402abc4b2a76";

/// Answers with the host it was called by, what it was sent, and some values of its own.
fn server() -> (String, String) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let host = format!("127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let host = request.headers().iter().find(|h| h.field.equiv("Host")).map(|h| h.value.to_string());
            let cookie = tiny_http::Header::from_bytes("Set-Cookie", "role=manager-of-shop").unwrap();
            let answer = json!({"headers": {"host": host}, "path": request.url(), "sent": body, "token": LOGIN, "team": "green-team", "code": "4711"});
            let _ = request.respond(tiny_http::Response::from_string(answer.to_string()).with_header(cookie));
        }
    });
    (format!("http://{host}"), host)
}

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

/// `dev` of `shop` with `base` and `rows`; no allowed host, everything of "Agent approvals" on Allow.
fn shop(rows: Vec<EnvVar>) -> (Fixture, String) {
    let (base, host) = server();
    let f = Fixture::new();
    f.set_approvals(AgentApprovals::RELAXED);
    let variables = [vec![visible("base", &base)], rows].concat();
    f.environments("shop").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    (f, host)
}

fn capture(rule: Value) -> Vec<Capture> {
    vec![serde_json::from_value(rule).unwrap()]
}

fn host_capture() -> Vec<Capture> {
    capture(json!({"from": "body", "path": "$.headers.host", "into": "seen_host"}))
}

fn save(f: &Fixture, at: &str, doc: RequestDoc) {
    f.ws.write_request(&path(at), &doc).unwrap();
}

fn get(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), ..Default::default() }
}

/// The app's own server. A question about a send or run is answered with no.
fn mcp(f: &Fixture) -> McpServerHandle {
    let ctx = f.context(Caller::Mcp);
    start_mcp_server(McpServerOptions::new(0, "t"), Arc::new(move |_: Option<&str>| Ok(ctx.clone()))).unwrap()
}

/// The tool's text and whether it is an error.
fn call(server: &McpServerHandle, name: &str, arguments: Value) -> (String, bool) {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://127.0.0.1:{}/mcp", server.port());
    let reply: Value = serde_json::from_str(&client.post(url).header("Authorization", "Bearer t").body(body.to_string()).send().unwrap().text().unwrap()).unwrap();
    (reply["result"]["content"][0]["text"].as_str().unwrap().to_string(), reply["result"]["isError"].as_bool().unwrap())
}

fn run(server: &McpServerHandle, name: &str, arguments: Value) -> Value {
    let (text, failed) = call(server, name, arguments);
    assert!(!failed, "{name}: {text}");
    serde_json::from_str(&text).unwrap()
}

fn run_error(server: &McpServerHandle, name: &str, arguments: Value) -> String {
    let (text, failed) = call(server, name, arguments);
    assert!(failed, "{name}: {text}");
    text
}

fn sent(ctx: &McpServerHandle, at: &str) -> Value {
    run(ctx, "send_request", json!({"path": at, "environment": "dev"}))
}

fn environment(ctx: &McpServerHandle) -> String {
    run(ctx, "read_environment", json!({"collection": "shop", "environment": "dev"})).to_string()
}

#[test]
fn the_host_of_the_request_is_kept_as_a_visible_variable() {
    let (f, host) = shop(Vec::new());
    save(&f, "shop/flow/1 get", RequestDoc { captures: host_capture(), ..get("{{base}}/get") });
    save(&f, "shop/flow/2 use", get("http://{{seen_host}}/post"));
    let ctx = mcp(&f);
    let out = sent(&ctx, "shop/flow/1 get");
    let note = out["captures"][0]["note"].as_str().unwrap();
    assert!(note.contains("not kept as a secret") && !note.contains(&host) && out["captures"][0]["warning"].is_null(), "{out}");
    assert!(out["body"].as_str().unwrap().contains(&host) && !out.to_string().contains("{{seen_host}}"), "{out}");
    let shown = environment(&ctx);
    assert!(shown.contains(&format!("http://{host}")) && !shown.contains("{{seen_host}}"), "{shown}");
    let row = f.environments("shop").load("dev").unwrap().variables.into_iter().find(|v| v.key == "seen_host").unwrap();
    assert!(!row.secret && row.value == host);
    let report = run(&ctx, "run_collection", json!({"path": "shop/flow", "environment": "dev"}));
    assert_eq!(report["success"], true, "{report}");
    assert!(report["results"][0]["note"].as_str().unwrap().starts_with("capture into seen_host: not kept as a secret"), "{report}");
    assert!(!is_locked(&f.ws, Caller::Mcp));
}

/// For one run the same holds, and a schedule changes no visible variable of the environment.
#[test]
fn a_visible_value_of_a_run_reaches_its_later_requests() {
    for (caller, scope) in [(Caller::Mcp, "run"), (Caller::Schedule, "environment")] {
        let (f, _) = shop(Vec::new());
        let rule = capture(json!({"from": "body", "path": "$.headers.host", "into": "seen_host", "scope": scope}));
        save(&f, "shop/flow/1 get", RequestDoc { captures: rule, ..get("{{base}}/get") });
        save(&f, "shop/flow/2 use", get("{{base}}/at/{{seen_host}}"));
        let target = path("shop/flow");
        let plan = req_core::collection_runner::plan_run(&f.ws, &target).unwrap();
        let options = req_core::collection_runner::RunOptions { environment: Some("dev".into()), ..Default::default() };
        let context = SendContext::new(f.ws.clone(), Arc::new(|_| false));
        let report = req_core::collection_runner::run_collection(&context, &target, &plan, &options, caller, |_| {}).unwrap();
        assert!(report.is_success() && report.results[1].url.contains("/at/127.0.0.1"), "{caller}: {report:?}");
        assert!(!f.environments("shop").load("dev").unwrap().variables.iter().any(|v| v.key == "seen_host"), "{caller}");
    }
}

#[test]
fn a_part_of_a_visible_variable_is_no_secret_and_everything_else_is() {
    let (f, host) = shop(vec![visible("group", "the green-team of shop"), visible("role_name", "manager-of-shop"), visible("long_number", "147110")]);
    // Else an answer that repeats an earlier secret is withheld as a whole.
    f.trusted("shop").set_allowed_hosts(vec![host]).unwrap();
    let ctx = mcp(&f);
    let taken = |at: &str, rule: Value| {
        save(&f, at, RequestDoc { captures: capture(rule), ..get(&format!("{{{{base}}}}/{}", at.rsplit('/').next().unwrap())) });
        sent(&ctx, at)["captures"][0]["note"].is_string()
    };
    assert!(taken("shop/team", json!({"from": "body", "path": "$.team", "into": "team"})));
    assert!(!taken("shop/token", json!({"from": "body", "path": "$.token", "into": "token"})));
    assert!(!taken("shop/code", json!({"from": "body", "path": "$.code", "into": "code"})), "4711 is only a piece of the number");
    // Agents never see the value of a cookie, so a variable with the same text would tell them.
    assert!(!taken("shop/role", json!({"from": "cookie", "path": "role", "into": "role"})));
    let kept = f.environments("shop").load("dev").unwrap().variables;
    let secret = |key: &str| kept.iter().find(|v| v.key == key).unwrap().secret;
    assert_eq!(["team", "token", "code", "role"].map(secret), [false, true, true, true]);
    assert!(!contains(f.file("shop/environments/dev.env.json").as_bytes(), LOGIN));
}

/// An agent may write visible variables full of guesses; that must not make it see what is hidden already.
#[test]
fn guesses_in_a_visible_variable_uncover_no_known_field() {
    let (f, _) = shop(Vec::new());
    let ctx = mcp(&f);
    let rule = |into: &str| capture(json!({"from": "body", "path": "$.code", "into": into}));
    save(&f, "shop/login", RequestDoc { captures: rule("code"), ..get("{{base}}/login") });
    assert!(sent(&ctx, "shop/login")["body"].as_str().unwrap().contains("{{code}}"));
    // The agent takes the variable away. The value stays known, so writing guesses down is a counted refusal.
    run(&ctx, "set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "code", "remove": true}]}));
    let error = run_error(&ctx, "set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "x", "value": "4710 4711 4712", "secret": false}]}));
    assert!(error.contains(GUESS_REFUSED), "{error}");
    // As if it had stood there before: the field hides its value, also from a capture into another name.
    let mut dev = f.environments("shop").load("dev").unwrap();
    dev.variables.push(visible("x", "4710 4711 4712"));
    f.environments("shop").save(&dev).unwrap();
    for into in ["code", "other"] {
        save(&f, "shop/login", RequestDoc { captures: rule(into), ..get("{{base}}/login") });
        let out = sent(&ctx, "shop/login");
        assert!(out["captures"][0]["note"].is_null() && !out["body"].as_str().unwrap().contains("4711"), "{into}: {out}");
    }
    unlock_agents(f.ws.root());
}

/// What an earlier version made of the host, and what is left of it when an agent takes the variable away.
#[test]
fn a_removed_secret_that_is_ordinary_text_stops_no_saved_request() {
    let (f, host) = shop(Vec::new());
    let ctx = mcp(&f);
    f.environments("shop").set_variable("dev", "seen_host", &host, Some(true)).unwrap();
    run(&ctx, "set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "seen_host", "remove": true}]}));
    // Hidden until the app ends: it could be a password inside a visible address.
    assert!(environment(&ctx).contains("http://{{seen_host}}"));
    let assertion: Assertion = serde_json::from_value(json!({"subject": "body", "path": "$.headers.host", "operator": "equals", "expected": host})).unwrap();
    for name in ["1", "2", "3", "4"] {
        let body = RequestBody::Raw { content_type: "text/plain".into(), text: format!("from {host}") };
        save(&f, &format!("shop/flow/{name}"), RequestDoc { method: "POST".into(), body, assertions: vec![assertion.clone()], ..get("{{base}}/post") });
    }
    save(&f, "shop/flow/5 literal", get(&format!("http://{host}/{{{{base}}}}")));
    for _ in 0..2 {
        let report = run(&ctx, "run_collection", json!({"path": "shop/flow", "environment": "dev"}));
        assert!(report["success"] == true && !report.to_string().contains(&host), "{report}");
    }
    let out = run(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": "{{base}}/inline"}}));
    assert!(out["status"] == 200 && out["body"].as_str().unwrap().contains("{{seen_host}}"), "{out}");
    assert!(!is_locked(&f.ws, Caller::Mcp));
    // The same text in the call itself is a hit, five of which lock.
    for _ in 0..5 {
        assert!(!is_locked(&f.ws, Caller::Mcp));
        let error = run_error(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": format!("http://{host}/inline")}}));
        assert!(error.contains(GUESS_REFUSED) && !error.contains("seen_host"), "{error}");
    }
    assert!(is_locked(&f.ws, Caller::Mcp));
    unlock_agents(f.ws.root());
}

/// Pieces an agent stored one by one: no single call held the secret, so the send is where the guess is found.
#[test]
fn a_secret_put_together_in_a_saved_request_is_still_a_counted_guess() {
    let (f, _) = shop(vec![EnvVar::new("pin", "abcd/efgh")]);
    let ctx = mcp(&f);
    let set = |key: &str, value: &str| run(&ctx, "set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": key, "value": value, "secret": false}]}));
    (set("a", "abcd"), set("b", "/efgh"), set("broken", "abcd\n/efgh"));
    run(&ctx, "create_folder", json!({"path": "shop/sub"}));
    run(&ctx, "save_folder_settings", json!({"path": "shop/sub", "settings": {"base_url": "{{base}}/abcd"}}));
    let mut refused = 0;
    for url in ["{{base}}/?q={{a}}{{b}}", "{{base}}/?q={{a}}/efgh", "{{base}}/{{broken}}", "{{base}}/abcd/./efgh", "/efgh"] {
        run(&ctx, "save_request", json!({"path": "shop/sub/r", "request": {"url": url}}));
        let error = run_error(&ctx, "send_request", json!({"path": "shop/sub/r", "environment": "dev"}));
        refused += 1;
        assert!(error.contains(GUESS_REFUSED) && is_locked(&f.ws, Caller::Mcp) == (refused == 5), "{url}: {error}");
    }
    unlock_agents(f.ws.root());
}

/// The setting "Replace a secret" counts for a run as for a single send.
#[test]
fn a_run_asks_about_a_replaced_secret_only_when_the_setting_says_so() {
    let (f, _) = shop(vec![EnvVar::new("session", "an-older-session-1")]);
    let rule = capture(json!({"from": "body", "path": "$.token", "into": "session"}));
    save(&f, "shop/flow/login", RequestDoc { captures: rule, ..get("{{base}}/login") });
    let call = json!({"path": "shop/flow", "environment": "dev"});
    let report = run(&mcp(&f), "run_collection", call.clone());
    assert_eq!(report["success"], true, "{report}");
    assert_eq!(f.environments("shop").load("dev").unwrap().vars()["session"], LOGIN);
    f.set_approvals(AgentApprovals::STRICT);
    assert!(run_error(&mcp(&f), "run_collection", call).contains("the run was not confirmed"));
}

/// The user's way out for a field whose variable an agent removed.
#[test]
fn the_user_ends_the_hiding_of_a_field_with_a_visible_variable() {
    let (f, _) = shop(Vec::new());
    let ctx = mcp(&f);
    let rule = capture(json!({"from": "body", "path": "$.team", "into": "team"}));
    save(&f, "shop/r", RequestDoc { captures: rule, ..get("{{base}}/r") });
    sent(&ctx, "shop/r");
    run(&ctx, "set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "team", "remove": true}]}));
    save(&f, "shop/r", get("{{base}}/r"));
    let hidden = |f: &Fixture| fields_in_vault(f).contains("$.team");
    assert!(hidden(&f));
    // An agent's variable of that name ends nothing, nor does a later save of the user that leaves it alone.
    run(&ctx, "set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "team", "value": "blue", "secret": false}]}));
    let store = f.environments("shop");
    let base = store.load("dev").unwrap().variables;
    store.save_edits("dev", &base, [base.clone(), vec![visible("more", "1")]].concat()).unwrap();
    assert!(hidden(&f));
    let base = store.load("dev").unwrap().variables;
    let edited = base.iter().map(|v| if v.key == "team" { visible("team", "red") } else { v.clone() }).collect();
    store.save_edits("dev", &base, edited).unwrap();
    assert!(!hidden(&f));
}

fn fields_in_vault(f: &Fixture) -> String {
    let file = f.data_dir.join("vault").join(format!("{}.vault", f.trusted("shop").id()));
    let plain = req_core::windows_dpapi_secret::unprotect(&std::fs::read(file).unwrap()).unwrap();
    serde_json::from_slice::<Value>(&plain).unwrap()["captured_fields"].to_string()
}

/// A header of the user's own that names the host is stored text as well, for an inline request too.
#[test]
fn inherited_text_is_no_guess_of_an_inline_request() {
    let (f, host) = shop(Vec::new());
    let ctx = mcp(&f);
    f.environments("shop").set_variable("other", "seen_host", &host, Some(true)).unwrap();
    let settings = req_core::folder_settings::FolderSettings { headers: vec![KeyValue::new("X-Origin", &host)], ..Default::default() };
    f.ws.write_folder_settings(&path("shop"), &settings).unwrap();
    let out = run(&ctx, "send_request", json!({"collection": "shop", "environment": "dev", "request": {"url": "{{base}}/x"}}));
    assert_eq!(out["status"], 200);
    let doc = get("{{base}}/x");
    let outcome = send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| false)), &path("shop/x"), &doc, Some("dev"), Caller::Chat);
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
}
