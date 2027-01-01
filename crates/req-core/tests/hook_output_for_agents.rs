//! What an agent learns of the hooks around its sends. A script may read secrets, and the agent may shape the request, so
//! nothing that could depend on a secret may reach it: no text, no length, no count, no name, no error.

mod common;
mod hook_common;

use common::{contains, path, run};
use hook_common::{REQUEST, Shop, answering, hooks, request, shop, shop_on, with_header};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::environment_store::EnvVar;
use req_core::request_captures::CaptureScope;
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::{is_locked, unlock_agents};
use req_core::send_gateway::SendOutcome;
use serde_json::{Value, json};
use std::sync::Arc;

/// Letters: digits also turn up in ids and times, which would then be masked now and then.
const PIN: &str = "wxyy";

/// The server says the same to everybody, so whatever differs comes from the app.
fn shop_with_pin() -> Shop {
    let shop = shop_on(answering(|got| if got.starts_with("/session") { (200, r#"{"session":"abcdefghijklmnopqrst"}"#.into()) } else { (200, "same".into()) }));
    let mut dev = shop.f.environments("shop").load("dev").unwrap();
    dev.variables.push(EnvVar::new("pin", PIN));
    shop.f.environments("shop").save(&dev).unwrap();
    shop.write_at("shop/auth/ping", &RequestDoc { url: "{{base}}/ping".into(), ..Default::default() });
    shop
}

fn agent(shop: &Shop, caller: Caller) -> ToolContext {
    ToolContext { confirm_send: Arc::new(|_| true), log: Some(shop.log.clone()), ..shop.f.context(caller) }
}

/// Without what is different for every send: ids, times and the headers of the test server.
fn settled(mut value: Value) -> Value {
    match &mut value {
        Value::Object(fields) => {
            for key in ["id", "response_id", "at_ms", "run_id", "now_ms", "started_ms", "finished_ms", "elapsed_ms", "time_ms", "duration_ms", "avg_ms", "p50_ms", "p95_ms", "p99_ms", "headers"] {
                fields.remove(key);
            }
            fields.values_mut().for_each(|value| *value = settled(value.take()));
        }
        Value::Array(rows) => rows.iter_mut().for_each(|value| *value = settled(value.take())),
        _ => {}
    }
    value
}

/// Only as part of an address: the digits alone can also be in a time.
fn without_port(value: Value, shop: &Shop) -> Value {
    serde_json::from_str(&value.to_string().replace(&format!("127.0.0.1:{}", shop.port), "HOST")).unwrap()
}

fn send(shop: &Shop, caller: Caller) -> Value {
    run(&agent(shop, caller), "send_request", json!({"path": REQUEST, "environment": "dev"}))
}

/// Everything the tools tell about one send and one run of the request with the guess `a` + `b`.
fn told(before: &str, after: &str, guess: (&str, &str), caller: Caller) -> Value {
    let shop = shop_with_pin();
    let doc = RequestDoc { method: "POST".into(), ..with_header(with_header(request(before, after), "X-A", guess.0), "X-B", guess.1) };
    shop.write(&doc);
    shop.approve();
    let ctx = agent(&shop, caller);
    let sent = default_registry().run(&ctx, "send_request", &json!({"path": REQUEST, "environment": "dev"})).unwrap_or_else(|error| json!(format!("{error:#}")));
    let report = run(&ctx, "run_collection", json!({"path": "shop/auth", "environment": "dev", "requests": [REQUEST], "iterations": 2, "stop_on_failure": true}));
    let again = run(&ctx, "read_run_report", json!({"id": report["id"]}));
    let reports = run(&ctx, "read_run_report", json!({}));
    let log = run(&ctx, "query_request_log", json!({"include_bodies": true}));
    let found: Vec<Value> = ["y=1", "ping", "/orders"].iter().map(|text| run(&ctx, "query_request_log", json!({"text": text}))).collect();
    let stats = run(&ctx, "request_stats", json!({}));
    let all = json!([sent, report, again, reports, log, found, stats]);
    without_port(settled(all), &shop)
}

#[test]
fn an_agent_cannot_confirm_a_guess_with_the_output_of_a_hook() {
    const RIGHT: &str = "const ok = vars.get('pin') === request.headers.get('X-A') + request.headers.get('X-B');";
    let before = [
        "if (ok) console.log('yes');",
        "console.log(ok ? 'a' : 'a\\nb');",
        "console.log(vars.get('pin').startsWith(request.headers.get('X-A') + request.headers.get('X-B')[1]));",
        "console.log([...vars.get('pin')].reverse().join('') === request.headers.get('X-B') + request.headers.get('X-A').split('').reverse().join(''));",
        "if (ok) request.headers.set('X-Y', '1');",
        "if (ok) request.query.set('y', '1');",
        "if (ok) request.body.setText('something much longer than before');",
        "if (ok) send('auth/ping');",
        "if (ok) send('auth/nothing-there');",
        "if (ok) vars['s' + 'et']('some' + 'thing', 'a-long-enough-value-1');",
    ];
    let after = [
        "if (ok) console.log('yes');",
        "if (ok) throw new Error('yes');",
        "if (ok) null.x;",
        "if (ok) send('auth/ping');",
        "if (ok) { for (let i = 0; i < 400000; i++) console.log('much'); }",
        "if (ok) vars['s' + 'et']('some' + 'thing', 'a-long-enough-value-1');",
    ];
    let scripts = before.iter().map(|script| (format!("{RIGHT} {script}"), String::new())).chain(after.iter().map(|script| (String::new(), format!("{RIGHT} {script}"))));
    for (before, after) in scripts {
        for caller in [Caller::Mcp, Caller::Chat] {
            let (right, wrong) = (told(&before, &after, ("wx", "yy"), caller), told(&before, &after, ("wx", "yz"), caller));
            assert_eq!(right, wrong, "{before}{after}");
        }
    }
}

/// A second try drops the first answer. That there was one is not told either.
#[test]
fn a_retry_that_depends_on_a_secret_is_not_told() {
    let script = |guess: &str| format!("if (vars.get('pin') === '{}' + '{}') return retry();", &guess[..2], &guess[2..]);
    let told = |guess: &str| {
        let shop = shop_with_pin();
        shop.write(&request("console.log('visible')", &script(guess)));
        shop.approve();
        let (sent, log) = (send(&shop, Caller::Mcp), run(&agent(&shop, Caller::Mcp), "query_request_log", json!({"include_bodies": true})));
        (settled(sent), without_port(settled(log), &shop), shop.got().len())
    };
    let (right, wrong) = (told(PIN), told("wxyz"));
    assert_eq!((right.2, wrong.2), (2, 1), "it did go out twice");
    assert_eq!((right.0, right.1), (wrong.0, wrong.1));
}

/// That nothing was sent cannot be hidden. Which hook it was and what it said can.
#[test]
fn a_hook_that_failed_after_reading_a_secret_says_nothing_more() {
    let shop = shop_with_pin();
    shop.write_folder("shop", "if (vars.get('pin').length > 9) throw new Error('long');", "");
    shop.write(&request("throw new Error('short')", ""));
    shop.approve();
    let refused = common::run_error(&agent(&shop, Caller::Mcp), "send_request", json!({"path": REQUEST, "environment": "dev"}));
    assert_eq!(refused, "A hook failed, so nothing was sent. Only the user can see which one and why, in the app");
    let report = run(&agent(&shop, Caller::Mcp), "run_collection", json!({"path": "shop/auth", "environment": "dev", "requests": [REQUEST]}));
    let log = run(&agent(&shop, Caller::Mcp), "query_request_log", json!({}));
    for text in [report.to_string(), log.to_string()] {
        assert!(!text.contains("short") && !text.contains("request before") && text.contains("A hook failed, so nothing was sent"), "{text}");
    }
}

#[test]
fn output_that_no_secret_can_have_touched_is_shown() {
    let shop = shop();
    shop.write_folder("shop", "console.log('for', vars.get('base').slice(0, 7), request.method); request.headers.set('X-Trace', 'abc');", "");
    shop.write(&with_header(request("console.log(vars.get('token').length)", "console.log(response.status)"), "X-Key", "{{token}}"));
    shop.approve();
    let result = send(&shop, Caller::Mcp);
    let hooks = result["hooks"].as_array().unwrap();
    assert_eq!((&hooks[0]["name"], &hooks[0]["console"], &hooks[0]["changes"]), (&json!("collection before"), &json!("for http:// GET"), &json!(["header X-Trace"])));
    assert!(hooks[0]["time_ms"].is_u64());
    for (hook, name) in hooks[1..].iter().zip(["request before", "request after"]) {
        let fields: Vec<&String> = hook.as_object().unwrap().keys().collect();
        assert_eq!((hook["name"].as_str(), fields.len()), (Some(name), 2), "{hook}");
        assert!(hook["withheld"].as_str().unwrap().contains("only the user"), "{hook}");
    }
    assert!(hooks.len() == 3 && !contains(result.to_string().as_bytes(), common::TOKEN));
    // The user sees all of it.
    let record = shop.send();
    assert_eq!(record.record().hooks.iter().map(|hook| hook.console.clone()).collect::<Vec<_>>(), ["for http:// GET", "17", "200"].map(|line| line.replace("17", &common::TOKEN.len().to_string())));
}

#[test]
fn a_failure_no_secret_can_have_caused_is_told() {
    let shop = shop();
    shop.write(&request("\nthrow new Error('no order id')", ""));
    shop.approve();
    let refused = common::run_error(&agent(&shop, Caller::Chat), "send_request", json!({"path": REQUEST, "environment": "dev"}));
    assert_eq!(refused, "The hook \"request before\" failed, so nothing was sent. Line 2: no order id");
    shop.write(&request("", "throw new Error('no order id')"));
    shop.approve();
    assert_eq!(send(&shop, Caller::Chat)["hooks"][0]["error"], "Line 1: no order id");
}

/// Without a secret read: the output itself would become the name of the secret that was guessed.
#[test]
fn a_guess_that_a_hook_only_prints_is_refused_and_counted() {
    for (script, part) in [("console.log(request.headers.get('X-A') + request.headers.get('X-B'))", "wx"), ("throw new Error(request.headers.get('X-A') + request.headers.get('X-B'))", "wx"), ("request.headers.set('X-' + request.headers.get('X-A') + request.headers.get('X-B'), '1')", "wx")] {
        let shop = shop_with_pin();
        shop.write(&with_header(with_header(request(script, ""), "X-A", part), "X-B", "yy"));
        shop.approve();
        let ctx = agent(&shop, Caller::Mcp);
        for _ in 0..5 {
            assert!(!is_locked(&shop.f.ws, Caller::Mcp), "{script}");
            let refused = common::run_error(&ctx, "send_request", json!({"path": REQUEST, "environment": "dev"}));
            assert!(!refused.contains("{{pin}}") && !refused.contains(PIN), "{refused}");
        }
        assert!(is_locked(&shop.f.ws, Caller::Mcp) && shop.got().is_empty(), "each one counts: {script}");
        unlock_agents(shop.f.ws.root());
    }
    // After the answer the request has gone out; the output is held back and it counts all the same.
    let shop = shop_with_pin();
    shop.write(&with_header(with_header(request("", "console.log(request.headers.get('X-A') + request.headers.get('X-B'))"), "X-A", "wx"), "X-B", "yy"));
    shop.approve();
    for _ in 0..5 {
        assert!(!is_locked(&shop.f.ws, Caller::Mcp));
        let result = send(&shop, Caller::Mcp);
        assert!(result["hooks"][0]["withheld"].is_string() && !result.to_string().contains("{{pin}}"), "{result}");
    }
    assert!(is_locked(&shop.f.ws, Caller::Mcp));
}

/// What is hidden in the answer for an agent, a script has read: a cookie, a token a capture takes, an answer of `send`.
#[test]
fn what_an_answer_hides_a_script_does_not_tell() {
    let shop = shop_with_pin();
    let capture = serde_json::from_value(json!({"into": "session", "scope": CaptureScope::Run, "source": "body", "path": "$.session"})).unwrap();
    let doc = RequestDoc { url: "{{base}}/session".into(), captures: vec![capture], hooks: hooks("", "console.log(response.json().session[0])"), ..Default::default() };
    shop.write(&doc);
    shop.approve();
    assert!(send(&shop, Caller::Mcp)["hooks"][0]["withheld"].is_string());

    shop.write_at("shop/auth/ping", &RequestDoc { url: "{{base}}/session".into(), ..Default::default() });
    shop.write(&request("console.log((await send('auth/ping')).json().session)", ""));
    shop.approve();
    let result = send(&shop, Caller::Mcp);
    assert!(result["hooks"][0]["withheld"].is_string() && !result.to_string().contains("abcdefghij"), "{result}");
}

/// A script the user wrote with a secret in it: comparing with it is reading it.
#[test]
fn a_secret_written_into_a_script_counts_as_read() {
    let shop = shop_with_pin();
    shop.write(&with_header(request("console.log(request.headers.get('X-A') === 'wxyy'.slice(0, 2))", ""), "X-A", "wx"));
    shop.approve();
    assert!(send(&shop, Caller::Mcp)["hooks"][0]["withheld"].is_string());
}

#[test]
fn long_output_is_cut_for_an_agent() {
    let shop = shop();
    shop.write(&request("for (let i = 0; i < 3000; i++) console.log('line', i)", ""));
    shop.approve();
    let result = send(&shop, Caller::Mcp);
    let console = result["hooks"][0]["console"].as_str().unwrap();
    assert!(console.starts_with("line 0\nline 1\n") && console.ends_with("(cut)") && console.len() < 4200, "{}", console.len());
}

/// The rows of requests that hooks sent would tell whether a hook sent one.
#[test]
fn the_log_shows_an_agent_no_request_of_a_hook() {
    let shop = shop_with_pin();
    shop.write(&request("send('auth/ping')", ""));
    shop.approve();
    let SendOutcome::Sent { .. } = shop.send() else { panic!() };
    assert_eq!(shop.rows().len(), 2);
    let rows = run(&agent(&shop, Caller::Mcp), "query_request_log", json!({}));
    let rows = rows["rows"].as_array().unwrap();
    assert_eq!((rows.len(), &rows[0]["item_path"]), (1, &json!(REQUEST)));
    for field in ["hook_count", "hook_error", "send_id", "parent_send_id", "sent_by_hook"] {
        assert!(rows[0].get(field).is_none(), "{field}");
    }
    assert_eq!(run(&agent(&shop, Caller::Mcp), "request_stats", json!({}))["kpis"]["requests"], 1);
    let _ = path(REQUEST);
}