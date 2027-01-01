//! A yes to a write ends with its environment (R6-9), and a panel tells what a check tells of its hooks (R6-11).

mod common;
mod hook_common;

use common::path;
use hook_common::unattended::wait_for;
use hook_common::{REQUEST, Shop, request, shop};
use req_core::approvals_inbox::{PendingKind, pending_approvals};
use req_core::caller_policy::Caller;
use req_core::dashboard_panel_store::{Panel, PanelRef, save_panel};
use req_core::environment_store::{EnvVar, Environment};
use req_core::hook_write_approvals::confirm_shown_write;
use req_core::request_model::RequestDoc;
use req_core::schedule_approvals::prepare_approval;
use req_core::schedule_runner::JobId;
use serde_json::json;

const LITERAL: &str = "vars.set('session', 'value-made-by-a-hook')";
const MADE: &str = "vars.set('oth' + 'er', 'value-made-by-a-hook')";

fn environment(shop: &Shop, name: &str) -> Environment {
    Environment { name: name.into(), variables: vec![EnvVar { secret: false, ..EnvVar::new("base", &shop.base) }], ..Default::default() }
}

/// Which writes wait when the request is sent with this environment.
fn waiting(shop: &Shop, name: &str) -> Vec<String> {
    let doc = shop.f.ws.read_request(&path(REQUEST)).unwrap();
    let outcome = req_core::send_gateway::send_saved(&shop.ctx, &path(REQUEST), &doc, Some(name), Caller::User);
    outcome.record().hooks[0].waiting.clone()
}

fn confirm_all(shop: &Shop) {
    for item in pending_approvals(&shop.f.ws).items {
        if let PendingKind::HookWrite(write) = item.kind {
            confirm_shown_write(&shop.f.ws, &write).unwrap();
        }
    }
}

#[test]
fn a_yes_to_a_write_ends_with_the_environment() {
    let shop = shop();
    let store = shop.f.environments("shop");
    shop.write(&request(&format!("{LITERAL}; {MADE}"), ""));
    shop.approve();
    assert_eq!(waiting(&shop, "dev"), ["other"]);
    confirm_all(&shop);
    assert!(waiting(&shop, "dev").is_empty());
    store.delete("dev").unwrap();
    store.save(&environment(&shop, "dev")).unwrap();
    assert_eq!(waiting(&shop, "dev"), ["session", "other"], "it is another one with the same name");
    // It can get a yes of its own, also a second time.
    confirm_all(&shop);
    assert!(waiting(&shop, "dev").is_empty());
    store.delete("Dev").unwrap();
    store.save(&environment(&shop, "dev")).unwrap();
    assert_eq!(waiting(&shop, "dev"), ["session", "other"]);
    confirm_all(&shop);
    // Renamed: neither the new name nor another one that takes the old name has a yes.
    store.rename("dev", "test").unwrap();
    store.save(&environment(&shop, "dev")).unwrap();
    assert_eq!([waiting(&shop, "dev").len(), waiting(&shop, "test").len()], [2, 2]);
    // Editing it changes nothing.
    confirm_all(&shop);
    store.save(&store.load("dev").unwrap()).unwrap();
    assert!(waiting(&shop, "dev").is_empty());
}

fn panel(shop: &Shop, before: &str, after: &str) -> Option<String> {
    shop.write(&RequestDoc { url: "{{base}}/numbers".into(), ..request(before, after) });
    shop.approve();
    let id = PanelRef::new("shop", "numbers").unwrap();
    let panel: Panel = serde_json::from_value(json!({"title": "Numbers", "request": REQUEST, "environment": "dev", "refresh_minutes": 5, "rule": {"items": "$[*]", "x": "$.day", "y": "$.n"}})).unwrap();
    save_panel(&shop.f.ws, &id, &panel).unwrap();
    let job = JobId::Panel(id);
    prepare_approval(&shop.f.ws, &job).unwrap().commit(&shop.f.ws).unwrap();
    wait_for(shop, &job)
}

#[test]
fn a_panel_tells_what_its_hooks_did_not_do() {
    let numbers = || hook_common::shop_on(hook_common::answering(|_| (200, r#"[{"day": "a", "n": 1}]"#.into())));
    assert_eq!(panel(&numbers(), "", ""), None);
    for (before, after, text) in [
        ("", "throw new Error('no session')", "Hook failed: request after"),
        (MADE, "", "confirmation): other"),
        ("try { await send('auth/none') } catch {}", "", "request before: "),
    ] {
        let shop = numbers();
        let error = panel(&shop, before, after).unwrap_or_default();
        assert!(error.contains(text) && !error.contains("value-made-by-a-hook"), "{before}{after}: {error}");
    }
}
