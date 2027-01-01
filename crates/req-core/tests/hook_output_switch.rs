//! The user's switch "Show output to agents (secrets masked)" of one approved hook: what an agent reads then, what stays
//! hidden all the same, and that nothing but the user's click turns it on.

mod common;
mod hook_common;

use common::{TOKEN, path, run, run_error};
use hook_common::{REQUEST, Shop, answering, request, shop, shop_on, with_header};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::hook_approvals::{approve_hook, show_output_to_agents};
use req_core::hook_chain::hooks_of_request;
use req_core::hook_item_moves::rename_by_user;
use req_core::request_hooks::{HookPlace, HookSlot};
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const NOT_SHOWN: &str = "(line not shown: it looks like an encoded value)";

fn agent(shop: &Shop) -> ToolContext {
    ToolContext { confirm_send: Arc::new(|_| true), log: Some(shop.log.clone()), ..shop.f.context(Caller::Mcp) }
}

fn place(slot: HookSlot) -> HookPlace {
    HookPlace::request(&path(REQUEST), slot)
}

/// The hooks of the request with the switch on, each approved before.
fn switched(shop: &Shop, doc: &RequestDoc) {
    shop.write(doc);
    shop.approve();
    for (slot, script) in [(HookSlot::Before, &doc.hooks.before), (HookSlot::After, &doc.hooks.after)] {
        if !script.is_empty() {
            show_output_to_agents(&shop.f.ws, "shop", &place(slot), script, true).unwrap();
        }
    }
}

fn send(shop: &Shop) -> Value {
    run(&agent(shop), "send_request", json!({"path": REQUEST, "environment": "dev"}))
}

/// By slot, as the chain of a send has it.
fn is_on(shop: &Shop, at: &str) -> Vec<bool> {
    let at = path(at);
    let chain = hooks_of_request(&shop.f.ws, &at, &shop.f.ws.read_request(&at).unwrap()).unwrap();
    chain.before.iter().chain(&chain.after).map(|hook| hook.show_to_agents).collect()
}

#[test]
fn with_the_switch_an_agent_reads_the_masked_output() {
    let shop = shop();
    let doc = with_header(request("console.log('token is', vars.get('token')); request.headers.set('X-Trace', 'abc')", "console.log('status', response.status)"), "X-Key", "{{token}}");
    shop.write(&doc);
    shop.approve();
    assert!(send(&shop)["hooks"].as_array().unwrap().iter().all(|hook| hook["withheld"].is_string()), "off by default");
    switched(&shop, &doc);
    let result = send(&shop);
    assert_eq!((&result["hooks"][0]["console"], &result["hooks"][1]["console"]), (&json!("token is {{token}}"), &json!("status 200")), "{result}");
    // Only what the switch says: neither what the hook changed nor how long it took.
    assert!(result["hooks"][0]["changes"].is_null() && result["hooks"][0]["time_ms"].is_null(), "{result}");
    assert!(!result.to_string().contains(TOKEN));
    // Reports and the log go on as before.
    let ctx = agent(&shop);
    let report = run(&ctx, "run_collection", json!({"path": "shop/auth", "environment": "dev", "requests": [REQUEST]}));
    let log = run(&ctx, "query_request_log", json!({"include_bodies": true}));
    assert!(!report.to_string().contains("token is") && !log.to_string().contains("token is"));
}

#[test]
fn a_line_with_an_encoded_value_is_left_out() {
    let shop = shop();
    let script = "console.log('first'); console.log('up', vars.get('token').toUpperCase().replaceAll('-', '_') + '_padded'); console.log('last'); throw new Error('x' + vars.get('token').split('').reverse().join('') + 'yz')";
    switched(&shop, &request("", script));
    let result = send(&shop);
    let hook = &result["hooks"][0];
    assert_eq!(hook["console"], format!("first\n{NOT_SHOWN}\nlast"), "{result}");
    assert_eq!(hook["error"], NOT_SHOWN, "{result}");
}

#[test]
fn the_error_of_a_hook_that_stopped_the_send_is_told() {
    let shop = shop();
    switched(&shop, &request("vars.get('token'); throw new Error('no order id')", ""));
    let refused = run_error(&agent(&shop), "send_request", json!({"path": REQUEST, "environment": "dev"}));
    assert_eq!(refused, "The hook \"request before\" failed, so nothing was sent. Line 1: no order id");
}

/// A name the script made up may be anything; one that stands in it the user has read.
#[test]
fn names_it_wrote_are_told_unless_they_look_made_up() {
    let shop = shop();
    let script = "vars.get('token'); vars.set('session_of_the_customer', 'a-long-value-1'); vars.set('n' + 'abcdefgh' + '01234567', 'a-long-value-2')";
    switched(&shop, &request("", script));
    let result = send(&shop);
    let hook = &result["hooks"][0];
    let names = format!("{}{}", hook["set"], hook["waiting"]);
    assert!(names.contains("session_of_the_customer") && names.contains(NOT_SHOWN) && !names.contains("nabcdefgh"), "{result}");
}

#[test]
fn values_of_send_stay_hidden() {
    let shop = shop_on(answering(|got| if got.starts_with("/session") { (200, r#"{"session":"short-sess","id":7,"user":{"mail":"ann@shop.test"}}"#.into()) } else { (200, "same".into()) }));
    shop.write_at("shop/auth/ping", &RequestDoc { url: "{{base}}/session?u={{user}}".into(), ..Default::default() });
    let script = "const got = (await send('auth/ping', { vars: { user: 'customer-9' } })).json(); console.log('sent', 'customer-9'); console.log('got', got.session, got.id, got.user.mail, 'done')";
    switched(&shop, &request(script, ""));
    let result = send(&shop);
    let console = result["hooks"][0]["console"].as_str().unwrap();
    assert!(console.starts_with("sent ") && console.ends_with(" done"), "{console}");
    for hidden in ["customer-9", "short-sess", " 7 ", "ann@shop.test"] {
        assert!(!console.contains(hidden), "{hidden}: {console}");
    }
}

/// That a hook had the request sent once more is not for the agent to know: each hook is there once.
#[test]
fn a_second_try_does_not_show_in_the_output() {
    let count = AtomicUsize::new(0);
    let shop = shop_on(answering(move |_| (if count.fetch_add(1, Ordering::SeqCst) == 0 { 401 } else { 200 }, "same".into())));
    switched(&shop, &request("console.log('has', vars.get('token'))", "if (response.status >= 400) return retry(); console.log('status', response.status)"));
    let result = send(&shop);
    assert_eq!(shop.got().len(), 2);
    let hooks = result["hooks"].as_array().unwrap();
    let consoles: Vec<&str> = hooks.iter().filter_map(|hook| hook["console"].as_str()).collect();
    assert_eq!((hooks.len(), consoles), (2, vec!["has {{token}}", "status 200"]), "{result}");
}

/// The switch is for hooks that read a secret, not for agents that guess one.
#[test]
fn a_guess_that_a_switched_hook_prints_is_refused() {
    let shop = shop();
    let (start, end) = TOKEN.split_at(8);
    switched(&shop, &with_header(with_header(request("console.log(request.headers.get('X-A') + request.headers.get('X-B'))", ""), "X-A", start), "X-B", end));
    let refused = run_error(&agent(&shop), "send_request", json!({"path": REQUEST, "environment": "dev"}));
    assert!(!refused.contains("{{token}}") && !refused.contains(TOKEN) && shop.got().is_empty(), "{refused}");
    req_core::secret_guess_guard::unlock_agents(shop.f.ws.root());
}

#[test]
fn it_ends_when_the_script_or_its_place_changes() {
    let shop = shop();
    let doc = request("console.log(1)", "console.log(2)");
    switched(&shop, &doc);
    assert_eq!(is_on(&shop, REQUEST), [true, true]);
    // The same text again, also with other line ends, is the same script.
    approve_hook(&shop.f.ws, "shop", &place(HookSlot::Before), "console.log(1)").unwrap();
    assert_eq!(is_on(&shop, REQUEST), [true, true]);
    shop.write(&request("console.log(11)", "console.log(2)"));
    assert_eq!(shop.waiting_names(), ["request before"]);
    shop.approve();
    assert_eq!(is_on(&shop, REQUEST), [false, true]);
    rename_by_user(&shop.f.ws, &path(REQUEST), &path("shop/auth/bills")).unwrap();
    assert_eq!(is_on(&shop, "shop/auth/bills"), [false, false], "approved there, but without the switch");
}

#[test]
fn only_an_approved_script_can_have_it() {
    let shop = shop();
    shop.write(&request("steal()", ""));
    let turn = |text: &str, slot| show_output_to_agents(&shop.f.ws, "shop", &place(slot), text, true);
    assert!(turn("steal()", HookSlot::Before).unwrap_err().to_string().contains("not the script you approved"));
    shop.approve();
    assert!(turn("something else", HookSlot::Before).is_err() && turn("", HookSlot::After).is_err() && turn("[]", HookSlot::Skip).is_err());
    turn("steal()", HookSlot::Before).unwrap();
    show_output_to_agents(&shop.f.ws, "shop", &place(HookSlot::Before), "steal()", false).unwrap();
    assert_eq!(is_on(&shop, REQUEST), [false]);
}

/// Neither a tool argument nor a file of the collection turns it on.
#[test]
fn no_tool_and_no_file_turns_it_on() {
    let shop = shop();
    let doc = request("console.log(vars.get('token').length)", "");
    shop.write(&doc);
    shop.approve();
    let ctx = agent(&shop);
    let hooks = json!({"before": doc.hooks.before, "show_to_agents": true, "showToAgents": true});
    for name in default_registry().names() {
        let args = json!({"path": REQUEST, "collection": "shop", "environment": "dev", "key": "x", "value": "abcd1", "show_to_agents": true, "show_output_to_agents": true, "request": {"hooks": hooks}, "settings": {"hooks": hooks}});
        let _ = default_registry().run(&ctx, name, &args);
        shop.write(&doc);
        shop.approve();
        assert!(is_on(&shop, REQUEST).iter().all(|on| !on), "{name}");
    }
    let definitions = default_registry().definitions().to_string();
    assert!(!definitions.contains("show_to_agents") && !definitions.contains("Show output to agents"));
    for file in ["shop/collection.json", "shop/auth/orders.req.json"] {
        let file = shop.f.ws.root().join(file);
        let mut text: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        text["show_to_agents"] = json!(true);
        text["approved_hooks"] = json!({"before:request:auth/orders": {"show_to_agents": true}});
        if text["hooks"].is_object() {
            text["hooks"]["show_to_agents"] = json!(true);
        }
        std::fs::write(&file, text.to_string()).unwrap();
    }
    assert!(is_on(&shop, REQUEST).iter().all(|on| !on));
}
