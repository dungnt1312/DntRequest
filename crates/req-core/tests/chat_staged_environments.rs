//! In review mode the chat's later calls see the variables it staged: "set variable, then send" works in one turn, by the
//! rules every send has, and nothing is written before the user applies it.

mod common;

use common::{Fixture, Seen, TOKEN, echo_server, path};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::environment_store::EnvVar;
use req_core::request_model::{KeyValue, RequestDoc};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

const NEW: &str = "new-7a6b5c4d3e2f";

struct Chat {
    f: Fixture,
    base: String,
    seen: Seen,
    journal: SharedJournal,
}

/// `shop` with `dev` (visible `base`, secret `token`, this server allowed) and the request `shop/ping`.
fn chat() -> Chat {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let doc = RequestDoc { url: "{{base}}/ping".into(), headers: vec![KeyValue::new("X-Key", "{{key}}"), KeyValue::new("X-Token", "{{token}}")], ..Default::default() };
    f.ws.write_request(&path("shop/ping"), &doc).unwrap();
    Chat { f, base, seen, journal: SharedJournal::default() }
}

fn variable(environment: &str, key: &str, value: &str) -> Value {
    json!({"collection": "shop", "environment": environment, "key": key, "value": value})
}

fn visible(environment: &str, key: &str, value: &str) -> Value {
    json!({"collection": "shop", "environment": environment, "key": key, "value": value, "secret": false})
}

impl Chat {
    fn session(&self, turn: u64) -> ChatWriteSession {
        let ctx = ToolContext { confirm_send: Arc::new(|_| true), ..self.f.context(Caller::Chat) };
        ChatWriteSession::new(ctx, true, self.journal.clone(), turn)
    }

    fn got(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// Every file of the workspace and of the vault, but not the review copies.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(at).unwrap().map(Result::unwrap) {
                if entry.path().is_file() {
                    out.insert(entry.path().display().to_string(), std::fs::read(entry.path()).unwrap());
                } else if entry.file_name() != "chat-staging" {
                    walk(&entry.path(), out);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.f.dir, &mut out);
        out
    }
}

fn error(result: anyhow::Result<Value>) -> String {
    format!("{:#}", result.unwrap_err())
}

#[test]
fn a_staged_variable_is_used_by_the_next_send_and_discard_leaves_no_trace() {
    let chat = chat();
    let before = chat.files();
    let session = chat.session(1);
    session.run("1", "set_environment_variable", &variable("dev", "key", NEW)).unwrap();
    let sent = session.run("2", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(chat.got()[0].contains(NEW), "{:?}", chat.got());
    assert!(!sent.to_string().contains(NEW) && sent["body"].as_str().unwrap().contains("{{key}}"), "{sent}");
    let read = session.run("3", "read_environment", &json!({"collection": "shop", "environment": "dev"})).unwrap();
    assert!(read["variables"].as_array().unwrap().iter().any(|row| row["key"] == "key" && row["secret"] == true && row["value"].is_null()), "{read}");
    // The next turn goes on from there.
    chat.session(2).run("4", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(chat.got()[1].contains(NEW));
    assert_eq!(chat.files(), before, "nothing is written before Apply");
    chat.journal.lock().unwrap().discard_all();
    let after = chat.session(3).run("5", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(after["unresolved_variables"].to_string().contains("key") && !chat.got()[2].contains(NEW), "{after}");
    assert_eq!(chat.files(), before);
}

#[test]
fn a_new_environment_can_be_used_before_it_is_written() {
    let chat = chat();
    let session = chat.session(1);
    for (call, args) in [visible("staging", "base", &chat.base), variable("staging", "key", NEW), variable("staging", "token", "other-token-value")].iter().enumerate() {
        session.run(&call.to_string(), "set_environment_variable", args).unwrap();
    }
    let listed = session.run("l", "list_environments", &json!({"collection": "shop"})).unwrap();
    assert_eq!(listed["environments"], json!(["dev", "staging"]));
    session.run("s", "send_request", &json!({"path": "shop/ping", "environment": "staging"})).unwrap();
    let report = session.run("r", "run_collection", &json!({"path": "shop", "environment": "staging"})).unwrap();
    assert_eq!((report["success"].as_bool(), chat.got().len()), (Some(true), 2), "{report}");
    assert!(chat.got().iter().all(|got| got.contains(NEW) && got.contains("other-token-value")));
    assert_eq!(chat.f.environments("shop").list().unwrap(), ["dev"]);
    let (applied, errors) = chat.journal.lock().unwrap().apply_all(&chat.f.ws);
    assert_eq!((applied.len(), errors), (3, Vec::new()));
    assert_eq!(chat.f.environments("shop").load("staging").unwrap().vars()["key"], NEW);
}

/// The user has not said yes to that yet.
#[test]
fn another_value_for_a_secret_is_not_used_before_it_is_applied() {
    let chat = chat();
    let session = chat.session(1);
    session.run("1", "set_environment_variable", &visible("dev", "key", "plain")).unwrap();
    let staged = session.run("2", "set_environment_variable", &variable("dev", "token", NEW)).unwrap();
    assert!(staged["note"].as_str().unwrap().contains("until the user applies"), "{staged}");
    let sent = session.run("3", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(chat.got()[0].contains(TOKEN) && !chat.got()[0].contains(NEW));
    assert!(!sent.to_string().contains(TOKEN));
    chat.journal.lock().unwrap().apply_all(&chat.f.ws);
    chat.session(2).run("4", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(chat.got()[1].contains(NEW));
}

/// `set_variables` by the same rules: what is new is used at once, a secret that is stored, also an empty one, keeps
/// what it has until the change is applied, and nothing can be read back.
#[test]
fn several_staged_variables_follow_the_rules_of_a_single_one() {
    let chat = chat();
    let store = chat.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("empty", ""));
    store.save(&dev).unwrap();
    let doc = RequestDoc { url: "{{base}}/ping".into(), headers: ["key", "token", "empty"].map(|name| KeyValue::new(format!("X-{name}"), format!("{{{{{name}}}}}"))).to_vec(), ..Default::default() };
    chat.f.ws.write_request(&path("shop/ping"), &doc).unwrap();
    let before = chat.files();
    let session = chat.session(1);
    let several = |variables: Value| json!({"collection": "shop", "environment": "dev", "variables": variables});
    let staged = session.run("1", "set_variables", &several(json!([{"key": "key", "value": NEW}, {"key": "token", "value": "other-token-value"}, {"key": "empty", "value": "filled-by-the-chat"}]))).unwrap();
    let note = staged["note"].as_str().unwrap();
    assert!(note.starts_with("token, empty ") && note.contains("until the user applies"), "{staged}");
    let sent = session.run("2", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    let got = chat.got()[0].clone();
    assert!(got.contains(NEW) && got.contains(TOKEN) && !got.contains("other-token-value") && !got.contains("filled-by-the-chat"), "{got}");
    assert!(!sent.to_string().contains(NEW), "{sent}");
    session.run("3", "set_variables", &several(json!([{"key": "copy", "value": format!("{NEW} other-token-value"), "secret": false}]))).unwrap();
    let read = session.run("4", "read_environment", &json!({"collection": "shop", "environment": "dev"})).unwrap();
    assert!(read.to_string().contains("copy") && !read.to_string().contains(NEW) && !read.to_string().contains("other-token-value"), "{read}");
    // One that is not possible stops the whole call.
    let refused = error(session.run("5", "set_variables", &several(json!([{"key": "fine", "value": "a-long-value"}, {"key": "token", "secret": false}]))));
    assert!(refused.contains("only the user can turn that off"), "{refused}");
    assert_eq!((chat.files(), chat.journal.lock().unwrap().pending().count()), (before, 2));
    let (applied, errors) = chat.journal.lock().unwrap().apply_all(&chat.f.ws);
    assert_eq!((applied.len(), errors), (2, Vec::new()));
    chat.session(2).run("6", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(chat.got()[1].contains("other-token-value") && chat.got()[1].contains("filled-by-the-chat"));
}

/// It may be empty on purpose, so filling it is the user's decision too.
#[test]
fn a_secret_without_a_value_gets_none_before_it_is_applied() {
    let chat = chat();
    let store = chat.f.environments("shop");
    let mut dev = store.load("dev").unwrap();
    dev.variables.push(EnvVar::new("key", ""));
    store.save(&dev).unwrap();
    let before = chat.files();
    let session = chat.session(1);
    let staged = session.run("1", "set_environment_variable", &variable("dev", "key", NEW)).unwrap();
    assert!(staged["note"].as_str().unwrap().contains("until the user applies"), "{staged}");
    session.run("2", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(!chat.got()[0].contains(NEW), "{:?}", chat.got());
    assert_eq!(chat.files(), before);
    chat.journal.lock().unwrap().apply_all(&chat.f.ws);
    chat.session(2).run("3", "send_request", &json!({"path": "shop/ping", "environment": "dev"})).unwrap();
    assert!(chat.got()[1].contains(NEW));
}

/// Also one that has no effect yet, so that the environment as the chat sees it does not hold it.
#[test]
fn a_staged_secret_cannot_be_read_back_through_a_visible_variable() {
    let chat = chat();
    let session = chat.session(1);
    session.run("1", "set_environment_variable", &variable("dev", "token", NEW)).unwrap();
    session.run("2", "set_environment_variable", &visible("dev", "copy", NEW)).unwrap();
    let read = session.run("3", "read_environment", &json!({"collection": "shop", "environment": "dev"})).unwrap();
    assert!(read["variables"].as_array().unwrap().iter().any(|row| row["key"] == "copy") && !read.to_string().contains(NEW), "{read}");
}

#[test]
fn a_staged_secret_goes_to_allowed_hosts_only_and_the_policy_counts() {
    let chat = chat();
    let (other, _, seen) = echo_server();
    let session = chat.session(1);
    session.run("1", "set_environment_variable", &variable("dev", "key", NEW)).unwrap();
    let inline = json!({"collection": "shop", "environment": "dev", "request": {"url": format!("{other}/x"), "headers": [{"key": "X-Key", "value": "{{key}}"}]}});
    let blocked = error(session.run("2", "send_request", &inline));
    assert!(blocked.starts_with("Blocked: ") && !blocked.contains(NEW) && seen.lock().unwrap().is_empty(), "{blocked}");
    // Also through a staged address.
    session.run("3", "set_environment_variable", &visible("dev", "base", &other)).unwrap();
    let blocked = error(session.run("4", "send_request", &json!({"path": "shop/ping", "environment": "dev"})));
    assert!(blocked.starts_with("Blocked: ") && seen.lock().unwrap().is_empty(), "{blocked}");
    // What the user forbids for an environment holds for the staged state of it.
    let deny: CallerPolicy = serde_json::from_value(json!({"chat": "deny"})).unwrap();
    chat.f.trusted("shop").set_environment_policy("dev", false, deny).unwrap();
    assert!(error(session.run("5", "send_request", &json!({"path": "shop/ping", "environment": "dev"}))).starts_with("Denied: "));
}

#[test]
fn what_could_not_be_applied_is_refused_when_it_is_staged() {
    let chat = chat();
    let session = chat.session(1);
    let refused = |args: Value| error(session.run("1", "set_environment_variable", &args));
    assert!(refused(visible("dev", "token", "visible-now")).contains("only the user can turn that off"));
    assert!(refused(variable("dev", "pin", "123")).contains("too short"));
    assert!(refused(variable("dev", "oauth_access_token", "a-long-value")).contains("filled in by the app"));
    assert!(refused(json!({"collection": "nowhere", "environment": "dev", "key": "a", "value": "a-long-value"})).contains("collection not found"));
    assert!(chat.journal.lock().unwrap().pending().next().is_none());
}

/// No trusted store yet: no secret leaves, and no file of the workspace or vault is made.
#[test]
fn a_collection_that_is_only_staged_can_be_sent_without_rights() {
    let chat = chat();
    let before = chat.files();
    let session = chat.session(1);
    session.run("1", "save_request", &json!({"path": "fresh/hello", "request": {"url": "{{base}}/hello"}})).unwrap();
    session.run("2", "save_request", &json!({"path": "fresh/secret", "request": {"url": "{{base}}/secret", "headers": [{"key": "X-Key", "value": "{{key}}"}]}})).unwrap();
    session.run("3", "set_environment_variable", &json!({"collection": "fresh", "environment": "dev", "key": "base", "value": chat.base, "secret": false})).unwrap();
    session.run("4", "set_environment_variable", &json!({"collection": "fresh", "environment": "dev", "key": "key", "value": NEW})).unwrap();
    assert_eq!(session.run("5", "send_request", &json!({"path": "fresh/hello"})).unwrap()["status"], 200);
    let blocked = error(session.run("6", "send_request", &json!({"path": "fresh/secret", "environment": "dev"})));
    assert!(blocked.starts_with("Blocked: ") && chat.got().len() == 1, "{blocked}");
    assert!(error(session.run("7", "run_collection", &json!({"path": "fresh"}))).contains("staged and not applied yet"));
    assert_eq!(chat.files(), before);
}

#[test]
fn two_staged_postman_environments_get_two_names() {
    let chat = chat();
    let session = chat.session(1);
    let text = json!({"name": "dev", "_postman_variable_scope": "environment", "values": [{"key": "key", "value": NEW, "enabled": true}]}).to_string();
    let import = |call: &str| session.run(call, "import_collection", &json!({"text": text, "collection": "shop"})).unwrap()["environments"][0].as_str().unwrap().to_string();
    let (first, second) = (import("1"), import("2"));
    assert!(first != "dev" && first != second, "{first}, {second}");
    let read = session.run("3", "read_environment", &json!({"collection": "shop", "environment": first})).unwrap();
    assert!(!read.to_string().contains(NEW) && read["variables"][0]["secret"] == true);
    let (applied, errors) = chat.journal.lock().unwrap().apply_all(&chat.f.ws);
    assert_eq!((applied.len(), errors), (2, Vec::new()));
}
