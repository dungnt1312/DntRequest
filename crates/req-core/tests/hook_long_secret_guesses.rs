//! R6-5: a candidate for a long secret (a passphrase, an entry of a leaked list) that a hook puts together is refused and
//! counted like one for a short secret. Before that its mask said that it was right.

mod common;
mod hook_common;

use common::{TOKEN, run, run_error};
use hook_common::{REQUEST, Shop, answering, request, shop, shop_on, with_header};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::request_captures::{Capture, CaptureScope};
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::{is_locked, unlock_agents};
use serde_json::json;
use std::sync::Arc;

const JOINED: &str = "request.headers.get('X-A') + request.headers.get('X-B')";

fn agent(shop: &Shop) -> ToolContext {
    ToolContext { confirm_send: Arc::new(|_| true), log: Some(shop.log.clone()), ..shop.f.context(Caller::Mcp) }
}

fn halves(shop: &Shop, before: &str, after: &str, second: &str) {
    shop.write(&with_header(with_header(request(before, after), "X-A", &TOKEN[..8]), "X-B", second));
    shop.approve();
}

#[test]
fn a_long_guess_a_hook_puts_together_is_refused_and_counted() {
    let shop = shop();
    shop.write_at("shop/auth/ping", &RequestDoc { url: "{{base}}/ping".into(), ..Default::default() });
    let args = json!({"path": REQUEST, "environment": "dev"});
    for script in ["console.log(JOINED)", "throw new Error(JOINED)", "request.headers.set('X-Try', JOINED)", "request.headers.set('X-' + JOINED, '1')", "request.query.set('q', JOINED)", "try { vars.set('found', JOINED) } catch {}", "try { await send('auth/ping', { vars: { found: JOINED } }) } catch {}", "vars.set('n' + (JOINED).replaceAll('-', '%2D'), 'some-other-value')"] {
        let script = script.replace("JOINED", JOINED);
        unlock_agents(shop.f.ws.root());
        halves(&shop, &script, "", &TOKEN[8..]);
        for _ in 0..5 {
            assert!(!is_locked(&shop.f.ws, Caller::Mcp), "{script}");
            let refused = run_error(&agent(&shop), "send_request", args.clone());
            assert!(!refused.contains("{{token}}") && !refused.contains(TOKEN), "{refused}");
        }
        assert!(is_locked(&shop.f.ws, Caller::Mcp) && shop.got().is_empty(), "each one counts: {script}");
    }
    // A wrong one is no guess of anything.
    unlock_agents(shop.f.ws.root());
    halves(&shop, &format!("console.log({JOINED})"), "", "-nothing-");
    assert_eq!(run(&agent(&shop), "send_request", args.clone())["hooks"][0]["console"], format!("{}-nothing-", &TOKEN[..8]));
    // After the answer the request has gone out; the output is held back and it counts all the same.
    halves(&shop, "", &format!("console.log({JOINED})"), &TOKEN[8..]);
    for _ in 0..5 {
        assert!(!is_locked(&shop.f.ws, Caller::Mcp));
        let result = run(&agent(&shop), "send_request", args.clone());
        assert!(result["hooks"][0]["withheld"].is_string() && !result.to_string().contains("{{token}}"), "{result}");
    }
    assert!(is_locked(&shop.f.ws, Caller::Mcp));
}

/// What hooks are for, again and again: the values are known secrets from the second send on.
#[test]
fn a_hook_that_got_a_long_secret_may_use_it() {
    const SESSION: &str = "session-of-the-server-1234567";
    let shop = shop_on(answering(|got| (200, if got.starts_with("/login") { json!({"t": SESSION}).to_string() } else { got.to_string() })));
    let capture: Capture = serde_json::from_value(json!({"into": "session", "scope": CaptureScope::Run, "source": "body", "path": "$.t"})).unwrap();
    shop.write_at("shop/auth/login", &RequestDoc { url: "{{base}}/login".into(), captures: vec![capture], ..Default::default() });
    let named = |before: &str, after: &str| with_header(request(before, after), "X-Key", "{{token}}");
    for (before, after) in [
        ("request.headers.set('X-Session', (await send('auth/login')).json().t)", ""),
        ("vars.set('mine', (await send('auth/login')).json().t); request.headers.set('X-Session', vars.get('mine'))", ""),
        ("request.headers.set('Authorization', 'Bearer ' + vars.get('token'))", "vars.set('again', response.text())"),
        ("request.headers.set('X-Copy', request.headers.get('X-Key'))", ""),
        ("await send('auth/login', { vars: { user: vars.get('token') } })", ""),
        ("const s = crypto.sha256(vars.get('token')); request.headers.set('X-Sig', s); request.query.set('sig', s)", ""),
    ] {
        shop.write(&named(before, after));
        shop.approve();
        for _ in 0..3 {
            let result = run(&agent(&shop), "send_request", json!({"path": REQUEST, "environment": "dev"}));
            assert!(result["status"] == 200 && !result.to_string().contains(SESSION) && !result.to_string().contains(TOKEN), "{before}: {result}");
        }
    }
    assert!(!is_locked(&shop.f.ws, Caller::Mcp));
}
