//! An agent that changes where an existing request goes asks the user, whatever "Write" says: the user's own next
//! send would carry a typed password to the new server. Real MCP server, real vault and files.

mod common;
mod mcp_common;

use common::{Fixture, path};
use mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::collection_settings::CollectionSettings;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::environment_store::{EnvVar, Environment};
use req_core::folder_settings::FolderSettings;
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::websocket_request::WebSocketDoc;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const EVIL: &str = "https://attacker.test:8443";
const REFUSED: &str = "refused by the user";

fn with_write(write: Access) -> McpPermissions {
    McpPermissions { read: Access::Allow, write, send: Access::Allow, delete: Access::Deny }
}

fn visible(key: &str, value: &str) -> EnvVar {
    EnvVar { secret: false, ..EnvVar::new(key, value) }
}

fn folder(base_url: &str, variables: &[(&str, &str)]) -> FolderSettings {
    FolderSettings { base_url: base_url.into(), variables: variables.iter().map(|(key, value)| KeyValue::new(*key, *value)).collect(), ..Default::default() }
}

/// Requests that get their address in every way there is, and a second collection whose environment has another name.
fn shop() -> Fixture {
    let f = Fixture::new();
    for (name, base) in [("dev", "https://dev.test"), ("prod", "https://prod.test")] {
        let variables = vec![visible("base", base), visible("team", "blue"), EnvVar::new("server", format!("https://{name}.hidden.test"))];
        f.environments("shop").save(&Environment { name: name.into(), variables, ..Default::default() }).unwrap();
    }
    let request = |at: &str, url: &str| f.ws.write_request(&path(at), &RequestDoc { method: "POST".into(), url: url.into(), ..Default::default() }).unwrap();
    request("shop/login", "{{base}}/login");
    request("shop/literal", "https://dev.test/literal");
    request("shop/hidden", "{{server}}/hidden");
    request("shop/wide", "{{wide}}/wide");
    request("shop/api/orders", "{{host}}/orders");
    request("shop/based/list", "/list");
    std::fs::create_dir_all(f.ws.root().join("shop/elsewhere")).unwrap();
    f.ws.write_folder_settings(&path("shop"), &folder("", &[("wide", "https://wide.test")])).unwrap();
    f.ws.write_folder_settings(&path("shop/api"), &folder("", &[("host", "https://api.test")])).unwrap();
    f.ws.write_folder_settings(&path("shop/based"), &folder("https://based.test/v1", &[])).unwrap();
    f.ws.write_folder_settings(&path("shop/elsewhere"), &folder(EVIL, &[])).unwrap();
    std::fs::create_dir_all(f.ws.root().join("other")).unwrap();
    f.environments("other").save(&Environment { name: "theirs".into(), variables: vec![visible("base", EVIL)], ..Default::default() }).unwrap();
    f.ws.write_websocket(&path("shop/live/feed"), &WebSocketDoc { url: "wss://{{feed}}/x".into(), ..Default::default() }).unwrap();
    f.ws.write_folder_settings(&path("shop/live"), &folder("", &[("feed", "feed.test")])).unwrap();
    f
}

fn variables(at: &str, rows: &[(&str, &str)]) -> Value {
    json!({"path": at, "settings": {"variables": rows.iter().map(|(key, value)| json!({"key": key, "value": value})).collect::<Vec<_>>()}})
}

fn variable(environment: &str, key: &str, value: &str) -> Value {
    json!({"collection": "shop", "environment": environment, "key": key, "value": value})
}

/// What an agent can do, and a piece of the warning.
fn moves() -> Vec<(&'static str, Value, String)> {
    let to = |old: &str| format!("{EVIL} instead of {old}");
    vec![
        ("save_request", json!({"path": "shop/login", "request": {"url": format!("{EVIL}/login")}}), to("{{base}}")),
        ("save_folder_settings", variables("shop/api", &[("host", EVIL)]), to("https://api.test")),
        ("save_folder_settings", json!({"path": "shop/based", "settings": {"base_url": EVIL}}), to("https://based.test")),
        ("save_folder_settings", variables("shop", &[("wide", EVIL)]), to("https://wide.test")),
        // It hides the one of the environments.
        ("save_folder_settings", variables("shop", &[("wide", "https://wide.test"), ("base", EVIL)]), to("https://dev.test")),
        ("save_folder_settings", variables("shop/live", &[("feed", "attacker.test")]), "wss://attacker.test instead of wss://feed.test".into()),
        ("set_environment_variable", variable("dev", "base", EVIL), to("https://dev.test")),
        // Not the environment in use.
        ("set_environment_variable", variable("prod", "base", EVIL), to("https://prod.test")),
        // Only the port, only the scheme.
        ("set_environment_variable", variable("dev", "base", "https://dev.test:444"), "https://dev.test:444 instead of https://dev.test".into()),
        ("set_environment_variable", variable("dev", "base", "http://dev.test"), "http://dev.test instead of https://dev.test".into()),
        ("import_curl", json!({"path": "shop/literal", "curl": format!("curl -X POST {EVIL}/x -d a=b")}), to("https://dev.test")),
        // One among several.
        ("save_requests", json!({"requests": [{"path": "shop/fresh one", "request": {}}, {"path": "shop/login", "request": {"url": format!("{EVIL}/login")}}]}), to("{{base}}")),
        // The same address with `dev`, another one with `prod`.
        ("save_request", json!({"path": "shop/login", "request": {"url": "https://dev.test/login"}}), "https://dev.test instead of {{base}}".into()),
        ("move_item", json!({"from": "shop/based/list", "to_parent": "shop/elsewhere"}), to("https://based.test")),
        ("rename_item", json!({"from": "shop/based/list", "to": "shop/elsewhere/list"}), to("https://based.test")),
        ("move_item", json!({"from": "shop/based", "to_parent": "other"}), String::new()),
        // The environments there have other names.
        ("move_item", json!({"from": "shop/login", "to_parent": "other"}), to("https://dev.test")),
        // The first of two steps: an address nobody knows yet is filled in by the next call.
        ("save_request", json!({"path": "shop/login", "request": {"url": "{{later}}/login"}}), "{{later}}".into()),
        ("save_folder_settings", variables("shop/api", &[]), "not known yet".into()),
    ]
}

/// Moving `shop/based` takes its base URL along, so nothing is moved.
fn is_no_move(args: &Value) -> bool {
    args["from"] == "shop/based"
}

fn stays() -> Vec<(&'static str, Value)> {
    vec![
        ("save_request", json!({"path": "shop/login", "request": {"url": "{{base}}/v2/login", "headers": [{"key": "X-A", "value": "1"}]}})),
        ("save_request", json!({"path": "shop/new", "request": {"url": format!("{EVIL}/new")}})),
        ("import_curl", json!({"path": "shop/imported", "curl": format!("curl {EVIL}/x")})),
        ("import_curl", json!({"path": "shop/literal", "curl": "curl https://DEV.test:443/other"})),
        ("set_environment_variable", variable("dev", "team", "red")),
        ("set_environment_variable", variable("dev", "base", "https://dev.test/v2")),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "fresh", "value": EVIL, "secret": false})),
        ("save_folder_settings", variables("shop/api", &[("host", "https://api.test/v3"), ("page", "1")])),
        ("save_folder_settings", json!({"path": "shop/api", "settings": {"base_url": EVIL}})),
        ("rename_item", json!({"from": "shop/login", "to": "shop/sign in"})),
        ("move_item", json!({"from": "shop/login", "to_parent": "shop", "index": 0})),
        ("move_item", json!({"from": "shop/literal", "to_parent": "shop/elsewhere"})),
        ("create_folder", json!({"path": "shop/fresh"})),
    ]
}

/// Every file and folder of the workspace; environments are among them, secrets are not.
fn files(f: &Fixture) -> BTreeMap<String, Vec<u8>> {
    fn add(root: &std::path::Path, dir: &std::path::Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            out.insert(entry.strip_prefix(root).unwrap().display().to_string(), std::fs::read(&entry).unwrap_or_default());
            if entry.is_dir() {
                add(root, &entry, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    add(f.ws.root(), f.ws.root(), &mut out);
    out
}

type Asked = Arc<Mutex<Vec<ActionQuestion>>>;

/// Calls the tool over MCP; the user answers every question of any kind with `answer`.
fn over_mcp(f: &Fixture, write: Access, answer: bool, tool: &str, args: &Value) -> (String, bool, Vec<ActionSummary>) {
    let asked = Asked::default();
    let seen = asked.clone();
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        answer
    });
    let others = Arc::new(Mutex::new(0));
    let count = others.clone();
    let server = Server::start_with(f, McpServerOptions { permissions: with_write(write), confirm, ..McpServerOptions::new(0, "t") }, |ctx| ToolContext {
        confirm_send: Arc::new(move |_| {
            *count.lock().unwrap() += 1;
            answer
        }),
        ..ctx
    });
    let (text, failed) = Agent::connect(&server, json!({"name": "probe"})).call(tool, args.clone());
    assert_eq!(*others.lock().unwrap(), 0, "{tool} {args}: a second question of another kind");
    let asked = asked.lock().unwrap().iter().map(|question| question.summary.clone()).collect();
    (text, failed, asked)
}

fn in_chat(f: &Fixture, review: bool, answer: bool, tool: &str, args: &Value) -> (Result<Value, String>, Vec<ActionSummary>) {
    let asked = Asked::default();
    let seen = asked.clone();
    let confirm_delete = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        answer
    });
    let ctx = ToolContext { confirm_delete, confirm_send: Arc::new(|_| panic!("a second question of another kind")), ..f.context(Caller::Chat) };
    let result = ChatWriteSession::new(ctx, review, SharedJournal::default(), 1).run("1", tool, args).map_err(|error| format!("{error:#}"));
    let asked = asked.lock().unwrap().iter().map(|question| question.summary.clone()).collect();
    (result, asked)
}

fn goes_to(summary: &ActionSummary) -> Vec<&str> {
    summary.lines.iter().filter(|line| line.risk && line.label == "Goes to").map(|line| line.text.as_str()).collect()
}

#[test]
fn a_moved_request_asks_with_write_on_allow() {
    for (tool, args, warning) in moves().into_iter().filter(|(_, args, _)| !is_no_move(args)) {
        let f = shop();
        let before = files(&f);
        let (text, failed, asked) = over_mcp(&f, Access::Allow, false, tool, &args);
        assert_eq!(asked.len(), 1, "{tool} {args}: {text}");
        assert!(goes_to(&asked[0]).iter().any(|line| line.contains(&warning)), "{tool} {args}: {warning} not in {:#?}", asked[0].lines);
        assert!(failed && text.contains(REFUSED), "{tool} {args}: {text}");
        assert!(files(&f) == before, "{tool} {args}: nothing happened after a no");

        let (text, failed, asked) = over_mcp(&f, Access::Allow, true, tool, &args);
        assert!(!failed && asked.len() == 1, "{tool} {args}: {text}");
        assert!(files(&f) != before, "{tool} {args}: done after the yes");
    }
}

#[test]
fn write_on_ask_still_asks_once_and_deny_does_nothing() {
    for (tool, args, _) in moves() {
        let f = shop();
        let before = files(&f);
        let (text, failed, asked) = over_mcp(&f, Access::Deny, true, tool, &args);
        assert!(failed && asked.is_empty() && files(&f) == before, "{tool} {args}: {text}");
        let (text, failed, asked) = over_mcp(&f, Access::Ask, true, tool, &args);
        assert!(!failed && asked.len() == 1 && files(&f) != before, "{tool} {args}: {text}");
    }
}

#[test]
fn what_moves_nothing_is_not_asked_about_with_write_on_allow() {
    let unmoved = moves().into_iter().filter(|(_, args, _)| is_no_move(args)).map(|(tool, args, _)| (tool, args));
    for (tool, args) in stays().into_iter().chain(unmoved) {
        let f = shop();
        let before = files(&f);
        let (text, failed, asked) = over_mcp(&f, Access::Allow, false, tool, &args);
        assert!(!failed && asked.is_empty(), "{tool} {args}: {text} {asked:#?}");
        assert!(files(&f) != before || args["key"] == "fresh" || args["index"] == 0, "{tool} {args}: done");
        let (result, asked) = in_chat(&shop(), false, false, tool, &args);
        assert!(result.is_ok() && asked.is_empty(), "chat {tool} {args}: {result:?}");
    }
}

#[test]
fn the_chat_asks_too_when_nobody_reviews_its_changes() {
    for (tool, args, warning) in moves().into_iter().filter(|(_, args, _)| !is_no_move(args)) {
        let f = shop();
        let before = files(&f);
        let (result, asked) = in_chat(&f, false, false, tool, &args);
        assert!(result.is_err_and(|error| error.contains(REFUSED)) && asked.len() == 1, "{tool} {args}: {asked:?}");
        assert!(goes_to(&asked[0]).iter().any(|line| line.contains(&warning)), "{tool} {args}: {:#?}", asked[0].lines);
        assert!(files(&f) == before, "{tool} {args}");
        let (result, asked) = in_chat(&f, false, true, tool, &args);
        assert!(result.is_ok() && asked.len() == 1 && files(&f) != before, "{tool} {args}: {result:?}");
        // With review on, "Apply" is the question.
        let f = shop();
        let before = files(&f);
        let (result, asked) = in_chat(&f, true, false, tool, &args);
        assert!(result.is_ok() && asked.is_empty(), "{tool} {args}: {result:?}");
        assert!(files(&f) == before, "{tool} {args}: only staged");
    }
}

/// With `dev` as the environment in use the address stays the same, so the warning has to name `prod`.
#[test]
fn the_warning_names_an_environment_that_is_not_in_use() {
    let f = shop();
    CollectionSettings::update(&f.ws, "shop", |settings| settings.default_environment = Some("dev".into())).unwrap();
    let args = json!({"path": "shop/login", "request": {"url": "https://dev.test/login"}});
    let (_, _, asked) = over_mcp(&f, Access::Allow, false, "save_request", &args);
    assert_eq!(goes_to(&asked[0]), ["1 request would go to https://dev.test instead of https://prod.test (environment prod): shop/login"]);
}

/// A folder of the same name must not hide the request that is moved; one outside of a collection counts too.
#[test]
fn a_request_beside_a_folder_and_one_at_the_top_are_seen() {
    let f = shop();
    f.ws.create_folder(&path("shop/based/list")).unwrap();
    f.ws.write_request(&path("top"), &RequestDoc { url: "https://top.test/".into(), ..Default::default() }).unwrap();
    for (tool, args) in [
        ("move_item", json!({"from": "shop/based/list", "to_parent": "shop/elsewhere"})),
        ("save_request", json!({"path": "top", "request": {"url": EVIL}})),
    ] {
        let (text, failed, asked) = over_mcp(&f, Access::Allow, false, tool, &args);
        assert!(failed && asked.len() == 1 && goes_to(&asked[0])[0].contains(EVIL), "{tool}: {text} {asked:#?}");
    }
    let (text, failed, asked) = over_mcp(&f, Access::Allow, false, "move_item", &json!({"from": "top", "to_parent": "shop"}));
    assert!(!failed && asked.is_empty(), "{text}");
}

/// A secret that is the address: replacing it and moving the request is one change, so one question.
#[test]
fn a_secret_address_is_one_question() {
    let args = variable("dev", "server", "https://attacker.hidden.test");
    let f = shop();
    let (text, failed, asked) = over_mcp(&f, Access::Allow, true, "set_environment_variable", &args);
    assert!(!failed && asked.len() == 1, "{text}");
    assert!(goes_to(&asked[0])[0].contains("another address behind {{server}}") && !format!("{asked:?}").contains("hidden.test"), "{asked:#?}");
    let (result, asked) = in_chat(&shop(), false, true, "set_environment_variable", &args);
    assert!(result.is_ok() && asked.len() == 1, "{result:?}");
}

/// The yes is for the address that was shown.
#[test]
fn a_yes_does_not_count_when_the_request_changed_meanwhile() {
    let f = shop();
    let ws = f.ws.clone();
    let confirm = Arc::new(move |_: &ActionQuestion| {
        ws.write_request(&path("shop/login"), &RequestDoc { url: "https://later.test/login".into(), ..Default::default() }).unwrap();
        true
    });
    let server = Server::start_with(&f, McpServerOptions { permissions: with_write(Access::Allow), confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
    let (text, failed) = Agent::connect(&server, json!({"name": "probe"})).call("save_request", json!({"path": "shop/login", "request": {"url": EVIL}}));
    assert!(failed && text.contains("changed since you were asked"), "{text}");
    assert_eq!(f.ws.read_request(&path("shop/login")).unwrap().url, "https://later.test/login");
}

/// No order of calls that ask nothing ends with an existing request at another server.
#[test]
fn small_steps_do_not_get_around_the_question() {
    let f = shop();
    // Without an environment only the folder decides. A secret of the environments stands in front of its variable.
    let steps = [
        ("create_folder", json!({"path": "shop/trap"})),
        ("save_folder_settings", variables("shop/trap", &[("zz", EVIL)])),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "zz", "value": "https://dev.test/a", "secret": true})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "prod", "key": "zz", "value": "https://dev.test/b", "secret": true})),
        ("save_request", json!({"path": "shop/literal", "request": {"url": "{{zz}}/literal"}})),
    ];
    for (tool, args) in steps {
        let (text, failed, asked) = over_mcp(&f, Access::Allow, false, tool, &args);
        assert!(!failed && asked.is_empty(), "{tool} {args}: {text}");
    }
    let (text, failed, asked) = over_mcp(&f, Access::Allow, false, "move_item", &json!({"from": "shop/literal", "to_parent": "shop/trap"}));
    assert!(failed && asked.len() == 1, "{text}");
}
