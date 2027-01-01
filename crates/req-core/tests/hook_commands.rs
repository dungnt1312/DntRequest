//! Hooks beside secrets from a command: nothing runs while a hook waits, and a signature is made over the value sent.

mod command_common;
mod common;

use command_common::{Shop, VALUE, assert_hidden, request, shop};
use common::path;
use req_core::caller_policy::Caller;
use req_core::command_secret::CommandSecret;
use req_core::hook_approvals::approve_hook;
use req_core::hook_chain::hooks_of_request;
use req_core::request_hooks::Hooks;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::{SendOutcome, SendQuestion};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn with_hooks(before: &str, after: &str) -> RequestDoc {
    RequestDoc { hooks: Hooks { before: before.into(), after: after.into(), ..Default::default() }, ..request() }
}

fn approve(shop: &Shop, doc: &RequestDoc) {
    let at = path("shop/orders");
    shop.f.ws.write_request(&at, doc).unwrap();
    for hook in hooks_of_request(&shop.f.ws, &at, doc).unwrap().waiting {
        approve_hook(&shop.f.ws, "shop", &hook.place, &hook.now).unwrap();
    }
}

#[test]
fn a_waiting_hook_blocks_before_any_question_or_command() {
    let shop = shop();
    let doc = with_hooks("console.log(1)", "");
    for caller in [Caller::User, Caller::Mcp, Caller::Schedule] {
        assert!(matches!(shop.send_as(&doc, "dev", caller), SendOutcome::Blocked { .. }));
    }
    assert_eq!((shop.runs("dev"), shop.asked.lock().unwrap().len(), shop.seen.lock().unwrap().len()), (0, 0, 0));
}

/// The command has not run while the question is open, and a script never sees what stands in for the value.
#[test]
fn a_hook_gets_the_value_and_only_after_the_yes() {
    let mut shop = shop();
    let doc = RequestDoc { headers: Vec::new(), ..with_hooks("request.headers.set('X-Key', vars.get('token')); console.log(vars.get('token'))", "") };
    approve(&shop, &doc);
    shop.f.mcp_asks();
    let ran = Arc::new(AtomicBool::new(false));
    let counter = shop.f.dir.join("runs-of-dev");
    let (seen, answer) = (ran.clone(), Arc::new(AtomicBool::new(false)));
    let yes = answer.clone();
    shop.ctx.confirm_send = Arc::new(move |_: &SendQuestion| {
        seen.fetch_or(counter.exists(), Ordering::SeqCst);
        yes.load(Ordering::SeqCst)
    });
    assert!(matches!(shop.send_as(&doc, "dev", Caller::Mcp), SendOutcome::Denied { .. }));
    assert_eq!(shop.runs("dev"), 0);
    answer.store(true, Ordering::SeqCst);
    let outcome = shop.send_as(&doc, "dev", Caller::Mcp);
    assert!(!ran.load(Ordering::SeqCst) && shop.runs("dev") == 1);
    assert_eq!(*shop.seen.lock().unwrap(), [format!("/orders {VALUE}1 ")]);
    assert_hidden(&outcome, VALUE);
    assert_eq!(outcome.record().hooks[0].console, "{{token}}");
}

#[test]
fn a_failing_command_is_an_error_in_the_script() {
    let shop = shop();
    let doc = RequestDoc { headers: Vec::new(), ..with_hooks("try { vars.get('token') } catch (e) { console.log(e.message) }", "") };
    approve(&shop, &doc);
    shop.unset();
    let outcome = shop.send(&doc);
    assert!(matches!(outcome, SendOutcome::Sent { .. }), "{outcome:?}");
    assert!(outcome.record().hooks[0].console.contains("token"), "{:?}", outcome.record().hooks);
}

#[test]
fn a_refresh_signs_again() {
    // The value is in the template, or only a script asks for it.
    for (doc, own) in [(with_hooks("request.query.set('sig', crypto.sha256(request.headers.get('X-Key')))", "console.log(response.status)"), true), (RequestDoc { headers: Vec::new(), ..with_hooks("const t = vars.get('token'); request.headers.set('X-Key', t); request.query.set('sig', crypto.sha256(t))", "") }, false)] {
        let shop = shop();
        approve(&shop, &doc);
        shop.send(&doc);
        shop.refuse(1);
        let outcome = shop.send(&doc);
        assert_eq!(outcome.record().status, Some(200));
        assert_eq!(outcome.record().retried.as_deref(), Some("retried after refreshing token"));
        let seen = shop.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 3);
        let sig = |line: &str| line.split("sig=").nth(1).unwrap().split(' ').next().unwrap().to_string();
        assert!(sig(&seen[0]) == sig(&seen[1]) && sig(&seen[1]) != sig(&seen[2]), "{seen:?}");
        assert!(seen[2].contains(&format!("{VALUE}2")));
        assert_hidden(&outcome, &sig(&seen[1]));
        assert_hidden(&outcome, &sig(&seen[2]));
        assert_eq!(outcome.record().hooks.len(), if own { 2 } else { 1 }, "one note per hook");
        assert_eq!(shop.rows().len(), 2);
    }
}

/// An agent that wrote the value out before anybody knew it was one.
#[test]
fn a_guess_is_found_when_a_hook_fetches_the_value() {
    let shop = shop();
    let doc = RequestDoc { headers: Vec::new(), url: format!("{{{{base}}}}/{VALUE}1"), ..with_hooks("vars.get('token')", "") };
    approve(&shop, &doc);
    let outcome = shop.send_as(&doc, "dev", Caller::Mcp);
    assert!(matches!(outcome, SendOutcome::Denied { .. }) && shop.seen.lock().unwrap().is_empty(), "{outcome:?}");
}

#[test]
fn stop_ends_a_hook() {
    let mut shop = shop();
    let doc = with_hooks("while (true) {}", "");
    approve(&shop, &doc);
    let cancel = Arc::new(AtomicBool::new(false));
    shop.ctx.cancel = Some(cancel.clone());
    let started = std::time::Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(700));
        cancel.store(true, Ordering::SeqCst);
    });
    let outcome = shop.send(&doc);
    assert!(started.elapsed().as_secs() < 4 && shop.seen.lock().unwrap().is_empty());
    assert_eq!(outcome.record().outcome, req_core::send_record::SendResult::Cancelled);
}

/// R5-5 with hooks: only a script asks for the value, and the server refuses every one.
#[test]
fn hooks_cause_one_refresh_in_30_seconds_too() {
    let shop = shop();
    let doc = RequestDoc { headers: Vec::new(), ..with_hooks("request.headers.set('X-Key', vars.get('token'))", "") };
    approve(&shop, &doc);
    (1..=9).for_each(|run| shop.refuse(run));
    let counted = || (shop.runs("dev"), shop.seen.lock().unwrap().len());
    shop.send(&doc);
    assert_eq!(counted(), (1, 1), "a fresh value is not refreshed");
    assert_eq!(shop.send(&doc).record().retried.as_deref(), Some("retried after refreshing token"));
    assert_eq!(counted(), (2, 3));
    for caller in [Caller::Mcp, Caller::User] {
        let outcome = shop.send_as(&doc, "dev", caller);
        assert_eq!((outcome.record().status, outcome.record().retried.as_deref(), outcome.record().hooks.len()), (Some(401), None, 1), "{caller}");
    }
    assert_eq!(counted(), (2, 5), "the kept value, once each");
}

/// R5-6 with hooks: what counts is the method on the wire, not the one of the template.
#[test]
fn a_post_made_by_a_hook_is_not_repeated_after_other_statuses() {
    for (status, repeated) in [(409, false), (401, true), (403, true)] {
        let shop = shop();
        let store = shop.f.environments("shop");
        let command = store.command_of("dev", "token").unwrap().unwrap();
        store.save_command("dev", "token", CommandSecret { refresh_on: vec![401, 403, 409], ..command }).unwrap();
        let doc = RequestDoc { url: format!("{{{{base}}}}/status/{status}"), ..with_hooks("request.method = 'POST'", "") };
        approve(&shop, &doc);
        shop.send(&doc);
        shop.refuse(1);
        let outcome = shop.send(&doc);
        assert_eq!((outcome.record().status, shop.seen.lock().unwrap().len()), if repeated { (Some(200), 3) } else { (Some(status), 2) }, "{status}");
        shop.send(&doc);
        assert!(shop.seen.lock().unwrap().last().unwrap().contains(&format!("{VALUE}2")), "the next send has another value: {status}");
    }
}

#[test]
fn a_hook_that_stops_the_second_request_does_not_hide_the_first() {
    let shop = shop();
    let doc = with_hooks(&format!("if (request.headers.get('X-Key') === '{VALUE}2') throw new Error('not this ' + request.headers.get('X-Key'))"), "");
    approve(&shop, &doc);
    shop.send(&doc);
    shop.refuse(1);
    let outcome = shop.send(&doc);
    assert!(matches!(outcome, SendOutcome::Failed { .. }) && shop.seen.lock().unwrap().len() == 2, "{outcome:?}");
    assert_eq!(outcome.record().retried.as_deref(), Some("sent once, the server answered 401; no new value for token"));
    assert!(outcome.record().error.as_deref().unwrap().contains("so the request was not sent again"), "{outcome:?}");
    assert_hidden(&outcome, VALUE);
}
