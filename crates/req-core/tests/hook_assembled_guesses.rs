//! Hooks that put a secret together after the first check: what goes out is checked once more.

mod command_common;
mod common;
mod hook_common;

use command_common::fixture_command;
use hook_common::{Shop, request, shop, with_header};
use req_core::caller_policy::Caller;
use req_core::environment_store::EnvVar;
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::{GUESS_REFUSED, is_locked, unlock_agents};
use req_core::send_gateway::SendOutcome;

const PASSWORD: &str = "hunter22";

fn shop_with(rows: &[(&str, &str)]) -> Shop {
    let shop = shop();
    let mut dev = shop.f.environments("shop").load("dev").unwrap();
    dev.variables.extend([("password", PASSWORD), ("a", "hunt"), ("b", "er22")].iter().chain(rows).map(|(key, value)| EnvVar::new(*key, *value)));
    shop.f.environments("shop").save(&dev).unwrap();
    shop
}

fn assert_refused(shop: &Shop, doc: &RequestDoc, caller: Caller) {
    let sent = shop.got().len();
    let outcome = shop.send_approved(doc, caller);
    let hook = &doc.hooks.before;
    assert!(matches!(&outcome, SendOutcome::Denied { reason, .. } if reason.contains(GUESS_REFUSED)), "{hook}: {outcome:?}");
    let record = serde_json::to_string(outcome.record()).unwrap().replace(&doc.url, "");
    assert!(shop.got().len() == sent && !record.contains("{{password}}"), "{hook}: {record}");
}

#[test]
fn a_hook_cannot_join_what_an_agent_stored() {
    let shop = shop_with(&[]);
    let named = |doc: RequestDoc| with_header(with_header(doc, "X-A", "{{a}}"), "X-B", "{{b}}");
    for before in [
        "request.headers.set('X-Try', vars.get('a') + vars.get('b')); console.log(vars.get('a') + vars.get('b'))",
        "request.headers.set('X-Try', request.headers.get('X-A') + request.headers.get('X-B'))",
        "request.query.set('q', request.headers.get('X-A') + request.headers.get('X-B'))",
        "request.url = request.url + '/' + vars.get('a') + vars.get('b')",
        "request.body.setText(JSON.stringify({q: vars.get('a') + vars.get('b')}))",
        "request.headers.set((vars.get('a') + vars.get('b')).toUpperCase(), '1')",
    ] {
        unlock_agents(shop.f.ws.root());
        for caller in [Caller::Chat, Caller::Mcp] {
            for _ in 0..5 {
                assert!(!is_locked(&shop.f.ws, caller));
                assert_refused(&shop, &named(request(before, "")), caller);
            }
            assert!(is_locked(&shop.f.ws, caller), "each one counts: {before}");
        }
        // The user's own sends and approved schedules are not looked at.
        for caller in [Caller::User, Caller::Schedule] {
            let outcome = shop.send_approved(&named(request(before, "")), caller);
            assert!(!format!("{outcome:?}").contains(GUESS_REFUSED), "{caller} {before}: {outcome:?}");
        }
    }
    // The secret is named elsewhere in the request, and the hook did not read it there.
    unlock_agents(shop.f.ws.root());
    let doc = RequestDoc { url: "{{base}}/{{password}}".into(), ..named(request("request.query.set('q', request.headers.get('X-A') + request.headers.get('X-B'))", "")) };
    assert_refused(&shop, &doc, Caller::Chat);
}

/// What hooks are for: signatures, and secrets the script asks for by name.
#[test]
fn a_hook_that_uses_a_secret_by_name_is_no_guess() {
    let shop = shop_with(&[]);
    let doc = |before: &str| with_header(RequestDoc { url: "{{base}}/{{password}}/x".into(), ..request(before, "") }, "X-P", "{{password}}");
    for before in [
        "request.headers.set('X-Key', vars.get('password'))",
        "request.headers.set('X-Key', 'Bearer ' + request.headers.get('X-P'))",
        "request.query.set('sig', crypto.sha256(vars.get('password')))",
        "request.query.set('space', 'a b%20')",
        "request.headers.set('X-Url', request.url)",
        "request.body.setText(JSON.stringify({password: vars.get('password'), again: vars.get('password')}))",
    ] {
        for _ in 0..6 {
            let outcome = shop.send_approved(&doc(before), Caller::Chat);
            assert!(matches!(outcome, SendOutcome::Sent { .. }), "{before}: {outcome:?}");
        }
    }
    assert!(!is_locked(&shop.f.ws, Caller::Chat));
}

/// The command gives its value after the first check.
#[test]
fn a_command_cannot_give_the_missing_piece() {
    let shop = shop_with(&[("late", "hunt1er22")]);
    let runs = shop.f.dir.join("runs");
    shop.f.environments("shop").save_command("dev", "half", fixture_command(&["count", runs.to_str().unwrap(), "0", "hunt"])).unwrap();
    // As a part of the template; then only a hook asks for it.
    let template = RequestDoc { url: "{{base}}/{{half}}{{b}}".into(), ..Default::default() };
    assert_refused(&shop, &template, Caller::Chat);
    std::fs::remove_file(&runs).unwrap();
    shop.f.environments("shop").save_command("dev", "half", fixture_command(&["count", runs.to_str().unwrap(), "1", "hunt"])).unwrap();
    let hooked = with_header(request("request.headers.set('X-Try', vars.get('half') + request.headers.get('X-B'))", ""), "X-B", "{{b}}");
    assert_refused(&shop, &hooked, Caller::Chat);
}
