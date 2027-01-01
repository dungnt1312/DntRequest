//! `retry()` and `vars.refresh` of a hook: at most two exchanges, counted on a real server, and every check again.

mod command_common;
mod common;
mod hook_common;

use command_common::{VALUE, fixture_command};
use common::{TOKEN, echo_server, path};
use hook_common::{REQUEST, Shop, answering, error_of, names, request, shop_on, with_header};
use req_core::capture_approvals::confirm_captures;
use req_core::caller_policy::Caller;
use req_core::command_secret::CommandSecret;
use req_core::request_model::RequestDoc;
use req_core::secret_guess_guard::take_alerts;
use req_core::send_gateway::SendOutcome;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const RETRY: &str = "if (response.status >= 400) return retry();";

/// Answers `/orders` with `statuses` in turn, the last one for ever; everything else with 200.
fn shop_that_answers(statuses: &'static [u16]) -> Shop {
    let count = AtomicUsize::new(0);
    shop_on(answering(move |got| if got.starts_with("/orders") { (statuses[count.fetch_add(1, Ordering::SeqCst).min(statuses.len() - 1)], got.to_string()) } else { (200, json!({"token": "token-of-a-login"}).to_string()) }))
}

/// `key` comes from a command that counts its runs.
fn add_command(shop: &Shop, refresh_on: Vec<u16>) -> PathBuf {
    let file = shop.f.dir.join("runs");
    let command = CommandSecret { refresh_on, ..fixture_command(&["count", file.to_str().unwrap(), "0", VALUE]) };
    shop.f.environments("shop").save_command("dev", "key", command).unwrap();
    file
}

fn runs(file: &Path) -> usize {
    std::fs::read_to_string(file).map_or(0, |text| text.lines().count())
}

fn status(outcome: &SendOutcome) -> Option<u16> {
    outcome.record().status
}

#[test]
fn retry_sends_once_more_and_logs_one_row() {
    let shop = shop_that_answers(&[401, 200]);
    let outcome = shop.send_approved(&request("request.headers.set('X-Try', crypto.randomUuid())", RETRY), Caller::User);
    assert_eq!((status(&outcome), outcome.record().retried.as_deref()), (Some(200), Some("retried by request after")));
    // The hooks before it ran again.
    assert_eq!(names(&outcome.record().hooks), ["request before", "request after", "request before", "request after"]);
    let tries: Vec<String> = shop.got().iter().filter_map(|got| got.lines().find(|line| line.to_lowercase().starts_with("x-try")).map(String::from)).collect();
    assert!(tries.len() == 2 && tries[0] != tries[1], "{tries:?}");
    let rows = shop.rows();
    assert_eq!((rows.len(), rows[0].row.status, rows[0].retried.as_deref()), (1, Some(200), Some("retried by request after")));
}

#[test]
fn a_second_retry_returns_the_answer() {
    let shop = shop_that_answers(&[401]);
    let outcome = shop.send_approved(&request("", RETRY), Caller::User);
    assert_eq!((status(&outcome), shop.got().len(), shop.rows().len()), (Some(401), 2, 1));
    assert_eq!(outcome.record().hooks[1].remarks, ["already retried once"]);
}

#[test]
fn retry_does_not_refill_the_budget() {
    let shop = shop_that_answers(&[401]);
    shop.write_at("shop/auth/login", &RequestDoc { url: "{{base}}/login".into(), ..Default::default() });
    let four = "for (let i = 0; i < 4; i++) try { await send('auth/login') } catch {}";
    let outcome = shop.send_approved(&request("", &format!("{four} {RETRY}")), Caller::User);
    assert_eq!(outcome.record().hooks.last().unwrap().error, None, "8 of 10");
    let outcome = shop.send_approved(&request(four, &format!("{four} {RETRY}")), Caller::User);
    let last = outcome.record().hooks.last().unwrap();
    assert_eq!(last.error.as_deref(), Some("The hooks of this send sent more than 10 requests in all"));
    let sent = |wanted: &str| shop.paths().iter().filter(|path| *path == wanted).count();
    assert_eq!((sent("/login"), sent("/orders")), (8 + 10, 2 + 1), "the second try stopped before it went out");
    assert_eq!(shop.rows().len(), 8 + 10 + 2, "one row for each send and one for each request of its hooks");
}

/// The server never stops to refuse: the refresh of the app and all three calls together end after two.
#[test]
fn refresh_and_retry_give_one_retry_in_all() {
    let shop = shop_that_answers(&[401]);
    let file = add_command(&shop, vec![401]);
    let script = "if (response.status === 401) { try { await vars.refresh('key') } catch (e) { console.log(e.message) } return retry(); }";
    // Nothing is kept yet, so the app has nothing to refresh: the hook does.
    let first = shop.send_approved(&with_header(request("", script), "X-Key", "{{key}}"), Caller::User);
    assert_eq!((shop.got().len(), runs(&file), first.record().retried.as_deref()), (2, 2, Some("retried by request after")));
    assert_eq!(first.record().hooks[0].refreshed, ["key"]);
    assert_eq!(first.record().hooks[1].console, "`key` got a new value less than 30 seconds ago, so its command was not run again");
    // And no new value for the next one either.
    let second = shop.send_as(Caller::User);
    assert_eq!((shop.got().len(), runs(&file), second.record().retried.as_deref()), (4, 2, Some("retried by request after")));
}

#[test]
fn a_refresh_by_the_app_uses_up_the_retry() {
    let shop = shop_that_answers(&[200, 401]);
    let file = add_command(&shop, vec![401]);
    shop.send_approved(&with_header(request("", RETRY), "X-Key", "{{key}}"), Caller::User);
    let outcome = shop.send_as(Caller::User);
    assert_eq!((shop.got().len(), runs(&file), outcome.record().retried.as_deref()), (3, 2, Some("retried after refreshing key")));
    assert_eq!(outcome.record().hooks.last().unwrap().remarks, ["already retried once"]);
}

#[test]
fn refresh_runs_the_command_again() {
    // The example of the plan: a server that answers 401 once.
    let shop = shop_that_answers(&[401, 200]);
    shop.f.mcp_asks();
    let file = add_command(&shop, Vec::new());
    let after = "if (response.status === 401) {\n  await vars.refresh(\"key\");\n  return retry();\n}";
    let outcome = shop.send_approved(&with_header(request("", after), "X-Key", "{{key}}"), Caller::Mcp);
    assert_eq!((status(&outcome), runs(&file), shop.rows().len()), (Some(200), 2, 1));
    let got = shop.got();
    assert!(got.len() == 2 && got[0].contains(&format!("{VALUE}1")) && got[1].contains(&format!("{VALUE}2")), "{got:?}");
    assert!(!shop.shown(&outcome).contains(VALUE));
    assert_eq!(shop.asked.lock().unwrap().len(), 1, "no second question for the second try");
}

#[test]
fn refresh_of_another_variable_is_refused() {
    let shop = shop_that_answers(&[200]);
    for name in ["token", "base", "none"] {
        let outcome = shop.send_approved(&request(&format!("await vars.refresh('{name}')"), ""), Caller::User);
        assert!(error_of(&outcome).ends_with(&format!("`{name}` is not a command secret")), "{}", error_of(&outcome));
    }
    assert!(shop.got().is_empty());
}

/// Same rule as for the refresh of the app.
#[test]
fn what_may_have_changed_something_is_not_sent_twice() {
    for (method, code, exchanges) in [("POST", 401, 2), ("POST", 403, 2), ("POST", 500, 1), ("DELETE", 409, 1), ("GET", 500, 2)] {
        let shop = shop_on(answering(move |got| (code, got.to_string())));
        let outcome = shop.send_approved(&RequestDoc { method: method.into(), ..request("", RETRY) }, Caller::User);
        assert_eq!((shop.got().len(), status(&outcome)), (exchanges, Some(code)), "{method} {code}");
        if exchanges == 1 {
            let remark = &outcome.record().hooks[0].remarks[0];
            assert!(remark.starts_with(&format!("not retried: the server may have done what this {method} asked for")), "{remark}");
        }
    }
    // A hook that makes a POST of a GET does not get around it.
    let shop = shop_that_answers(&[500]);
    let outcome = shop.send_approved(&request("request.method = 'POST'", RETRY), Caller::User);
    assert_eq!((shop.got().len(), outcome.record().retried.clone()), (1, None));
}

/// The hook writes the variable the address is made of, which the user has confirmed. This send does not follow.
#[test]
fn a_retry_cannot_go_elsewhere() {
    const MOVED: &str = "A hook changed where this request goes";
    let (elsewhere, other_port, seen) = echo_server();
    let new_shop = |statuses| {
        let shop = shop_that_answers(statuses);
        shop.f.also_allow(other_port);
        shop
    };
    for caller in [Caller::Mcp, Caller::Chat, Caller::Schedule] {
        let shop = new_shop(&[401, 200]);
        let after = format!("vars.set('base', '{elsewhere}'); return retry();");
        let outcome = shop.send_approved(&with_header(request("", &after), "X-Key", "{{token}}"), caller);
        assert_eq!(error_of(&outcome), MOVED, "{caller}");
        assert_eq!(outcome.record().retried.as_deref(), Some("sent once, the server answered 401; request after wanted a second try"));
        assert_eq!((shop.got().len(), shop.rows().len()), (1, 1));
        // A before-hook that writes it changes nothing in the request it belongs to.
        let shop = new_shop(&[200]);
        let outcome = shop.send_approved(&request(&format!("vars.set('base', '{elsewhere}')"), ""), caller);
        assert_eq!((error_of(&outcome).as_str(), shop.got().len()), ("", 1), "{caller}");
        // The rule holds for what the hooks before the second try do as well.
        let shop = new_shop(&[401, 200]);
        let before = format!("if (vars.get('again')) request.url = '{elsewhere}/orders'");
        let outcome = shop.send_approved(&request(&before, "vars.set('again', 'yes-again'); return retry();"), caller);
        assert_eq!((error_of(&outcome).as_str(), shop.got().len()), (MOVED, 1), "{caller}");
    }
    assert!(seen.lock().unwrap().is_empty());
    // The user's may, but a secret still goes to allowed hosts only.
    let shop = shop_that_answers(&[401]);
    let outcome = shop.send_approved(&with_header(request("", &format!("vars.set('base', '{elsewhere}'); return retry();")), "X-Key", "{{token}}"), Caller::User);
    assert!(error_of(&outcome).starts_with("Blocked: "), "{}", error_of(&outcome));
    assert!(seen.lock().unwrap().is_empty());
}

/// Log in after a 401 and send again: the captured token is in the second try.
#[test]
fn a_retry_uses_what_the_login_captured() {
    let shop = shop_that_answers(&[401, 200]);
    let capture = serde_json::from_value(json!({"into": "token", "from": "body", "path": "$.token"})).unwrap();
    let login = RequestDoc { method: "POST".into(), url: "{{base}}/login".into(), captures: vec![capture], ..Default::default() };
    shop.write_at("shop/auth/login", &login);
    confirm_captures(&shop.f.ws, &path("shop/auth/login"), &login, &[]).unwrap();
    let doc = with_header(request("", "if (response.status === 401) { await send('auth/login'); return retry(); }"), "X-Key", "{{token}}");
    let outcome = shop.send_approved(&doc, Caller::User);
    assert_eq!(status(&outcome), Some(200), "{:?}", outcome.record().hooks);
    let got = shop.got();
    assert_eq!(shop.paths(), ["/orders", "/login", "/orders"]);
    assert!(got[0].contains(TOKEN) && got[2].contains("token-of-a-login"), "{got:?}");
    let shown = shop.shown(&outcome);
    assert!(!shown.contains(TOKEN) && !shown.contains("token-of-a-login"), "{shown}");
    assert_eq!(shop.rows().iter().map(|row| row.row.item_path.clone().unwrap()).collect::<Vec<_>>(), ["shop/auth/login", REQUEST]);
}

/// An answer that nobody may see is not dropped for another one: the guess in it counts.
#[test]
fn a_withheld_answer_is_not_retried() {
    let shop = shop_on(answering(|_| (401, format!("so it is {TOKEN}"))));
    shop.f.trusted("shop").set_allowed_hosts(Vec::new()).unwrap();
    let outcome = shop.send_approved(&request("", "console.log(response.text()); return retry()"), Caller::Mcp);
    assert_eq!(shop.got().len(), 1);
    let record = outcome.record();
    assert!(record.response_body.as_ref().unwrap().starts_with("(response withheld") && record.hooks[0].console.starts_with("(not shown"), "{record:?}");
    assert_eq!(take_alerts().into_iter().filter(|alert| alert.root == shop.f.ws.root()).count(), 1);
}
