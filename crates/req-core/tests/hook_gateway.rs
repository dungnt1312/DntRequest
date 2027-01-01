//! Approved hooks around real sends: order, failures, what they may read, and which sends run them.

mod common;
mod hook_common;

use common::{TOKEN, path};
use hook_common::{REQUEST, error_of, hooks, names, request, shop, with_header};
use hmac::{Hmac, Mac};
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::hook_approvals::approve_hook;
use req_core::request_from_log::resend_problem;
use req_core::request_model::{RequestBody, RequestDoc};
use req_core::send_gateway::{SendOutcome, send, send_saved};
use req_core::sent_echo::masked_request;
use sha2::Sha256;

fn hmac_hex(key: &str, data: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Adds `name` to a header, so that the server sees who ran and when.
fn mark(name: &str) -> String {
    format!("request.headers.set('X-Order', (request.headers.get('X-Order') ?? '') + '{name} ');")
}

#[test]
fn outer_hooks_run_first_and_last() {
    let shop = shop();
    shop.write_folder("shop", &mark("collection"), "console.log(response.status)");
    shop.write_folder("shop/auth", &mark("auth"), "console.log(response.status)");
    let outcome = shop.send_approved(&request(&mark("request"), "console.log(response.text().length > 0)"), Caller::User);
    assert_eq!(error_of(&outcome), "");
    assert!(shop.got()[0].contains("x-order: collection auth request\n"), "{:?}", shop.got());
    let ran = names(&outcome.record().hooks);
    assert_eq!(ran, ["collection before", "folder auth before", "request before", "request after", "folder auth after", "collection after"]);
    assert_eq!(outcome.record().hooks[3].console, "true");
    let row = &shop.rows()[0];
    assert_eq!((row.row.hook_count, &row.row.hook_error), (6, &None));
}

#[test]
fn a_failing_before_hook_sends_nothing() {
    let shop = shop();
    shop.write_folder("shop", "console.log('first');", "");
    let outcome = shop.send_approved(&request("console.log('here');\nthrow new Error('no key');", "console.log('never')"), Caller::User);
    assert!(matches!(outcome, SendOutcome::Failed { .. }) && shop.got().is_empty());
    assert_eq!(error_of(&outcome), "The hook \"request before\" failed, so nothing was sent. Line 2: no key");
    assert_eq!(names(&outcome.record().hooks), ["collection before", "request before"]);
    let row = &shop.rows()[0].row;
    assert_eq!((row.outcome.as_str(), row.hook_error.as_deref()), ("network_error", Some("Hook failed: request before: Line 2: no key")));
    // Others learn that it failed; what the script said stands in the notes only. An agent is told as long as no secret can
    // have caused it (`hook_output_for_agents`).
    assert_eq!(error_of(&shop.send_as(Caller::Schedule)), "The hook \"request before\" failed, so nothing was sent");
    assert_eq!(error_of(&shop.send_as(Caller::Mcp)), "The hook \"request before\" failed, so nothing was sent. Line 2: no key");
}

#[test]
fn a_failing_after_hook_keeps_the_answer() {
    let shop = shop();
    shop.write_folder("shop", "", "console.log('never')");
    let outcome = shop.send_approved(&request("", "null.x"), Caller::User);
    let SendOutcome::Sent { response, record } = &outcome else { panic!("{outcome:?}") };
    assert!(response.status == 200 && record.response_body.as_ref().unwrap().starts_with("/orders"));
    assert_eq!(names(&record.hooks), ["request after"], "the later one does not run");
    let row = &shop.rows()[0].row;
    assert!(row.outcome == "ok" && row.hook_error.as_ref().unwrap().starts_with("Hook failed: request after: Line 1: "), "{row:?}");
}

#[test]
fn a_waiting_hook_blocks_before_any_question() {
    let shop = shop();
    shop.write(&with_header(request("request.headers.set('A', '1')", ""), "X-Key", "{{token}}"));
    for caller in [Caller::User, Caller::Chat, Caller::Mcp, Caller::Schedule] {
        let outcome = shop.send_as(caller);
        assert!(matches!(&outcome, SendOutcome::Blocked { add_host: None, .. }));
        assert_eq!(error_of(&outcome), "A hook is waiting for your review: request before");
    }
    assert!(shop.asked.lock().unwrap().is_empty() && shop.got().is_empty());
    assert_eq!(shop.rows()[0].row.outcome, "blocked");
}

/// The published example of AWS: "ListUsers" of 2015-08-30, each signature being the key of the next.
#[test]
fn a_signature_reaches_the_server() {
    let shop = shop();
    let store = shop.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("aws_secret", "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"));
    store.save(&dev).unwrap();
    let script = r#"
const [date, day] = ["20150830T123600Z", "20150830"];
const headers = `content-type:${request.headers.get("Content-Type")}\nhost:iam.amazonaws.com\nx-amz-date:${date}\n`;
const signed = "content-type;host;x-amz-date";
const query = ["Action", "Version"].map((name) => `${name}=${request.query.get(name)}`).join("&");
const canonical = [request.method, "/", query, headers, signed, crypto.sha256(request.body.text())].join("\n");
const scope = `${day}/us-east-1/iam/aws4_request`;
const toSign = ["AWS4-HMAC-SHA256", date, scope, crypto.sha256(canonical)].join("\n");
let key = crypto.hmacSha256("AWS4" + vars.get("aws_secret"), day);
for (const part of ["us-east-1", "iam", "aws4_request", toSign]) key = crypto.hmacSha256(key, part, { keyEncoding: "hex" });
request.headers.set("Authorization", `AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/${scope}, SignedHeaders=${signed}, Signature=${key}`);
request.headers.set("X-Amz-Date", date);
"#;
    let doc = RequestDoc { url: "{{base}}/?Action=ListUsers&Version=2010-05-08".into(), ..with_header(request(script, ""), "Content-Type", "application/x-www-form-urlencoded; charset=utf-8") };
    let outcome = shop.send_approved(&doc, Caller::User);
    assert_eq!(error_of(&outcome), "");
    let signature = "5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7";
    assert!(shop.got()[0].contains(&format!("SignedHeaders=content-type;host;x-amz-date, Signature={signature}")), "{:?}", shop.got());
    assert!(!shop.shown(&outcome).contains(signature));
}

#[test]
fn send_again_uses_todays_approved_hooks() {
    let shop = shop();
    shop.send_approved(&request("request.headers.set('X-Version', 'one')", ""), Caller::User);
    let logged = shop.rows().remove(0);
    assert_eq!(resend_problem(&logged), Some("a hook changed it before it was sent"));
    // "Send again" reads the file of a saved request and goes through the gateway.
    shop.write(&request("request.headers.set('X-Version', 'two')", ""));
    assert!(error_of(&shop.send()).starts_with("A hook is waiting"));
    shop.approve();
    shop.send();
    assert!(shop.got()[1].contains("x-version: two"));
}

#[test]
fn two_environments_do_not_mix() {
    let shop = shop();
    let store = shop.f.environments("shop");
    let base = EnvVar { secret: false, ..EnvVar::new("base", &shop.base) };
    store.save(&Environment { name: "prod".into(), variables: vec![base, EnvVar::new("token", "prod-token-55aa")], ..Default::default() }).unwrap();
    let doc = request("request.headers.set('X-Sig', crypto.hmacSha256(vars.get('token'), request.headers.get('X-Which')))", "console.log(vars.get('token'))");
    shop.write(&doc);
    shop.approve();
    std::thread::scope(|threads| {
        for (environment, token) in [("dev", TOKEN), ("prod", "prod-token-55aa")] {
            let (shop, doc) = (&shop, with_header(doc.clone(), "X-Which", environment));
            threads.spawn(move || {
                for _ in 0..50 {
                    let outcome = send_saved(&shop.ctx, &path(REQUEST), &doc, Some(environment), Caller::User);
                    let SendOutcome::Sent { response, record } = &outcome else { panic!("{outcome:?}") };
                    let expected = format!("x-sig: {}", hmac_hex(token, environment));
                    assert!(String::from_utf8_lossy(&response.body).contains(&expected));
                    assert_eq!(record.hooks[1].console, "{{token}}");
                }
            });
        }
    });
    assert_eq!(shop.got().len(), 100);
}

#[test]
fn files_without_hooks_are_not_rewritten() {
    let shop = shop();
    let folder = r#"{
  "base_url": "https://a.test"
}"#;
    std::fs::write(shop.f.ws.root().join("shop/auth/folder.json"), folder).unwrap();
    let settings = shop.f.ws.read_folder_settings(&path("shop/auth")).unwrap();
    shop.f.ws.write_folder_settings(&path("shop/auth"), &settings).unwrap();
    assert_eq!(shop.f.file("shop/auth/folder.json"), folder);
    let plain = r#"{
  "method": "GET",
  "url": "https://a.test",
  "params": [],
  "headers": [],
  "body": {
    "type": "none"
  },
  "auth": {
    "type": "none"
  },
  "docs": ""
}"#;
    std::fs::write(shop.f.ws.root().join("shop/plain.req.json"), plain).unwrap();
    let doc = shop.f.ws.read_request(&path("shop/plain")).unwrap();
    shop.f.ws.write_request(&path("shop/plain"), &doc).unwrap();
    assert_eq!(shop.f.file("shop/plain.req.json"), plain);
    // And with hooks they come back as they were.
    let with = RequestDoc { skip_inherited: vec!["auth.after".into()], ..request("a()", "") };
    shop.write(&with);
    let file = shop.f.file("shop/auth/orders.req.json");
    assert!(file.contains("\"skipInherited\"") && file.contains("\"before\"") && !file.contains("\"after\""), "{file}");
    assert_eq!(shop.f.ws.read_request(&path(REQUEST)).unwrap(), with);
    let collection = FolderSettings { hooks: hooks("", "b()"), ..Default::default() };
    shop.f.ws.write_folder_settings(&path("shop"), &collection).unwrap();
    assert_eq!(shop.f.ws.read_folder_settings(&path("shop")).unwrap(), collection);
}

#[test]
fn the_question_names_the_hooks() {
    let shop = shop();
    shop.f.mcp_asks();
    shop.write_folder("shop", "console.log(1)", "");
    shop.send_approved(&request("", "console.log(2)"), Caller::Mcp);
    let asked = shop.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].details.hooks, ["collection before", "request after"]);
}

/// A request that is not saved has a collection and its hooks, but none of its own.
#[test]
fn an_inline_request_runs_the_hooks_of_its_collection() {
    let shop = shop();
    shop.write_folder("shop", &mark("collection"), "");
    let inline = RequestDoc { hooks: hooks("", ""), skip_inherited: vec!["collection.before".into()], ..request("", "") };
    let go = |doc: &RequestDoc, collection| error_of(&send(&shop.ctx, doc, collection, collection.map(|_| "dev"), Caller::User));
    assert_eq!(go(&inline, Some("shop")), "A hook is waiting for your review: collection before");
    let place = shop_hook(&shop);
    approve_hook(&shop.f.ws, "shop", &place, &mark("collection")).unwrap();
    assert_eq!(go(&inline, Some("shop")), "");
    assert!(shop.got()[0].contains("x-order: collection"), "nobody has said yes to skipping it");
    for collection in [Some("shop"), None] {
        assert_eq!(go(&request("a()", ""), collection), "The hooks of a request run only when it is saved in a collection");
    }
    let refused = common::run_error(&shop.f.context(Caller::Chat), "send_request", serde_json::json!({"collection": "shop", "request": {"url": "http://a.test", "hooks": {"before": "a()"}}}));
    assert!(refused.contains("hooks"), "{refused}");
}

fn shop_hook(_: &hook_common::Shop) -> req_core::request_hooks::HookPlace {
    req_core::request_hooks::HookPlace::folder(&path("shop"), req_core::request_hooks::HookSlot::Before)
}

#[test]
fn a_preview_runs_no_hook() {
    let shop = shop();
    shop.write_folder("shop", "request.headers.set('X-Hook', '1'); while (true) {}", "");
    let doc = request("throw new Error('ran')", "");
    shop.write(&doc);
    shop.approve();
    let shown = masked_request(&shop.ctx, Some("shop"), Some(&path(REQUEST)), Some("dev"), &doc).unwrap();
    assert!(shown.url.ends_with("/orders") && shown.headers.is_empty());
    assert!(shop.got().is_empty());
}

#[test]
fn a_hook_sees_what_the_request_sees_and_can_set_a_body() {
    let shop = shop();
    let script = "const body = request.body.json(); body.at = vars.get('base'); body.none = vars.get('missing'); request.body.setJson(body); request.query.set('n', '1 2');";
    let doc = RequestDoc { method: "POST".into(), body: RequestBody::Raw { content_type: "application/json".into(), text: "{\"key\":\"{{token}}\"}".into() }, ..request(script, "") };
    let outcome = shop.send_approved(&doc, Caller::User);
    assert_eq!(error_of(&outcome), "");
    let got = &shop.got()[0];
    assert!(got.starts_with("/orders?n=1%202\n") && got.ends_with(&format!("{{\"key\":\"{TOKEN}\",\"at\":\"{}\",\"none\":null}}", shop.base)), "{got}");
    assert!(got.contains("content-type: application/json"), "what it did not name stays");
    assert_eq!(outcome.record().hooks[0].changes, ["query n", "body"]);
}