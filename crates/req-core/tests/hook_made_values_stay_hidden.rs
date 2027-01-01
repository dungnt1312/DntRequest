//! R6-2: a signature a hook made, and a value it wants to write, stay hidden for agents after any number of newer ones
//! and after the app was started again. The app before the restart is a process of its own (see `command_secret_restart`).

mod common;
mod hook_common;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{path, run};
use hook_common::{REQUEST, Shop, answering, request, shop_on, with_header};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::{SendContext, send_saved};
use req_core::workspace_store::Workspace;
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};

const EARLIER_APP: &str = "REQ_TEST_EARLIER_APP_OF_HOOKS";
const SIGNS: &str = "request.headers.set('X-Sig', crypto.sha256(vars.get('token') + request.headers.get('X-N')))";
const WAITS: &str = "vars.set('ses' + 'sion', 'session-made-by-a-hook-1')";

/// Keeps the first signature it gets and gives it back, in several spellings, at `/stored`.
fn storing_shop() -> (Shop, Arc<Mutex<Option<String>>>) {
    let first: Arc<Mutex<Option<String>>> = Arc::default();
    let keep = first.clone();
    let shop = shop_on(answering(move |got| {
        let mut keep = keep.lock().unwrap();
        *keep = keep.take().or_else(|| got.lines().find_map(|line| line.to_lowercase().strip_prefix("x-sig: ").map(String::from)));
        (200, if got.starts_with("/stored") { spellings(keep.as_deref().unwrap_or_default()).join(" ") } else { "ok".into() })
    }));
    shop.write_at("shop/plain", &RequestDoc { url: "{{base}}/stored".into(), ..Default::default() });
    shop.write(&with_header(request(SIGNS, ""), "X-N", "0"));
    shop.approve();
    (shop, first)
}

fn spellings(signature: &str) -> Vec<String> {
    let bytes: Vec<u8> = signature.as_bytes().chunks(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect();
    vec![signature.to_string(), signature.to_uppercase(), STANDARD.encode(&bytes), STANDARD.encode(format!("user:{signature}")), format!("sha256={signature}"), "session-made-by-a-hook-1".into()]
}

fn agent(shop: &Shop) -> ToolContext {
    ToolContext { confirm_send: Arc::new(|_| true), log: Some(shop.log.clone()), ..shop.f.context(Caller::Chat) }
}

/// What an agent reads at `/stored`, and what the log keeps when the user reads it.
fn assert_hidden(shop: &Shop, first: &str, also: &str) {
    let answer = run(&agent(shop), "send_request", json!({"path": "shop/plain", "environment": "dev"})).to_string();
    let outcome = send_saved(&shop.ctx, &path("shop/plain"), &shop.f.ws.read_request(&path("shop/plain")).unwrap(), Some("dev"), Caller::User);
    for text in [answer, shop.shown(&outcome)] {
        assert!(text.contains("{{made by a hook}}"), "{text}");
        for secret in spellings(first).iter().take(4).map(String::as_str).chain([also]).filter(|secret| !secret.is_empty()) {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}

#[test]
fn newer_signatures_push_no_older_one_out() {
    let (shop, first) = storing_shop();
    let ctx = agent(&shop);
    for n in 0..=110 {
        shop.write(&with_header(request(SIGNS, ""), "X-N", &n.to_string()));
        run(&ctx, "send_request", json!({"path": REQUEST, "environment": "dev"}));
    }
    let first = first.lock().unwrap().clone().unwrap();
    assert_eq!(first.len(), 64);
    assert_hidden(&shop, &first, "");
}

/// Not a test of its own: the app before the restart.
#[test]
#[ignore = "started by the other tests of this file"]
fn earlier_app() {
    let Ok(dir) = std::env::var(EARLIER_APP) else { return };
    let ws = Workspace::open(Path::new(&dir).join("workspace")).unwrap().with_data_dir(Path::new(&dir).join("data"));
    let doc = ws.read_request(&path(REQUEST)).unwrap();
    let outcome = send_saved(&SendContext::new(ws, Arc::new(|_| true)), &path(REQUEST), &doc, Some("dev"), Caller::Mcp);
    assert_eq!(hook_common::error_of(&outcome), "");
}

#[test]
fn what_a_hook_made_stays_hidden_after_a_restart() {
    let (shop, first) = storing_shop();
    // The write waits: nobody has said yes to it.
    shop.write(&with_header(request(&format!("{SIGNS}; {WAITS}"), ""), "X-N", "0"));
    shop.approve();
    let mut app = std::process::Command::new(std::env::current_exe().unwrap());
    app.args(["--exact", "earlier_app", "--ignored"]).env(EARLIER_APP, &shop.f.dir).stdout(std::process::Stdio::null());
    assert!(app.status().unwrap().success());
    let first = first.lock().unwrap().clone().unwrap();
    assert_hidden(&shop, &first, "session-made-by-a-hook-1");
    // Nothing of it lies open on the disk.
    for file in std::fs::read_dir(shop.f.data_dir.join("vault")).unwrap().map(|entry| entry.unwrap().path()) {
        let bytes = std::fs::read(&file).unwrap();
        assert!(!common::contains(&bytes, "session-made-by-a-hook-1") && !common::contains(&bytes, &first[..16]), "{}", file.display());
    }
}
