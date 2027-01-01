//! What the user reads before an agent changes something, and that the yes counts for exactly that. Real MCP
//! server, real vault and files; what is asked is caught where the prompt gets it.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN, path};
use mcp_common::{Agent, Server};
use req_core::action_summary::ActionSummary;
use req_core::agent_activity_log::{ActivityFilter, ActivityRow};
use req_core::api_tool_registry::ToolContext;
use req_core::capture_approvals::confirm_captures;
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::mcp_action_question::{ActionQuestion, take_not_done};
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_captures::Capture;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::send_gateway::{SendContext, send_saved};
use req_core::text_diff::DiffKind;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const ASK: McpPermissions = McpPermissions { read: Access::Allow, write: Access::Ask, send: Access::Ask, delete: Access::Ask };

struct Asking {
    f: Fixture,
    server: Server,
    agent: Agent,
    asked: Arc<Mutex<Vec<ActionQuestion>>>,
}

/// `meanwhile` runs while the question is open; then the user says yes.
fn asking(f: Fixture, meanwhile: impl Fn(&Workspace) + Send + Sync + 'static) -> Asking {
    let asked: Arc<Mutex<Vec<ActionQuestion>>> = Default::default();
    let (seen, ws) = (asked.clone(), f.ws.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        meanwhile(&ws);
        true
    });
    let server = Server::start_with(&f, McpServerOptions { permissions: ASK, confirm, ..McpServerOptions::new(0, "t") }, |ctx| ctx);
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Asking { f, server, agent, asked }
}

fn shop() -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    f
}

#[test]
fn a_yes_does_not_count_when_the_target_changed_meanwhile() {
    let set_base = |ws: &Workspace, value: &str| {
        req_core::collection_environment_store::CollectionEnvironments::open(ws, "shop").unwrap().set_variable("dev", "base", value, None).unwrap();
    };
    let other = |ws: &Workspace, name: &str| ws.write_request(&path(name), &RequestDoc { url: "https://later.test".into(), ..Default::default() }).unwrap();
    type Meanwhile = Box<dyn Fn(&Workspace) + Send + Sync>;
    let cases: [(&str, Value, Meanwhile); 6] = [
        ("save_request", json!({"path": "shop/orders", "request": {"method": "POST"}}), Box::new(move |ws| other(ws, "shop/orders"))),
        ("save_request", json!({"path": "shop/new", "request": {"url": "{{base}}/new"}}), Box::new(move |ws| other(ws, "shop/new"))),
        ("delete_item", json!({"path": "shop"}), Box::new(move |ws| other(ws, "shop/just added"))),
        ("rename_item", json!({"from": "shop/orders", "to": "shop/all orders"}), Box::new(move |ws| other(ws, "shop/orders"))),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "base", "value": "https://b.test"}), Box::new(move |ws| set_base(ws, "https://a.test"))),
        ("save_folder_settings", json!({"path": "shop", "settings": {"base_url": "https://b.test"}}), Box::new(|ws| {
            ws.write_folder_settings(&path("shop"), &serde_json::from_value(json!({"base_url": "https://a.test"})).unwrap()).unwrap();
        })),
    ];
    for (tool, args, meanwhile) in cases {
        let a = asking(shop(), meanwhile);
        let (text, failed) = a.agent.call(tool, args.clone());
        assert!(failed && text.contains("changed since you were asked"), "{tool} {args}: {text}");
        assert!(a.f.ws.exists(&path("shop/orders")) && !a.f.ws.exists(&path("shop/all orders")), "{tool}: nothing was done");
        assert_ne!(a.f.environments("shop").load("dev").unwrap().variables[0].value, "https://b.test");
        assert_eq!(a.asked.lock().unwrap().len(), 1);
        drop(a.server);
        // Nothing changes meanwhile: the yes counts.
        let a = asking(shop(), |_| {});
        let (text, failed) = a.agent.call(tool, args);
        assert!(!failed, "{tool}: {text}");
    }
}

/// Every text the prompt can draw.
fn texts(question: &ActionQuestion) -> Vec<String> {
    let lines = question.summary.lines.iter().map(|line| format!("{}: {}", line.label, line.text));
    let details = question.summary.details.iter().map(|line| line.text.clone());
    [question.action.clone(), question.client.clone().unwrap_or_default()].into_iter().chain(lines).chain(details).collect()
}

impl Asking {
    /// What the user reads about this call.
    fn question(&self, tool: &str, args: Value) -> ActionQuestion {
        self.agent.call(tool, args);
        self.asked.lock().unwrap().pop().expect("no question was asked")
    }

    fn rows(&self) -> Vec<ActivityRow> {
        self.server.log.flush();
        self.server.log.agent_activity(&ActivityFilter::default(), 100).unwrap()
    }
}

fn line<'a>(summary: &'a ActionSummary, label: &str) -> &'a str {
    &summary.lines.iter().find(|line| line.label == label).unwrap_or_else(|| panic!("no line {label}: {summary:#?}")).text
}

fn risks(summary: &ActionSummary) -> Vec<&'static str> {
    summary.lines.iter().filter(|line| line.risk).map(|line| line.label).collect()
}

#[test]
fn a_changed_request_is_shown_section_by_section() {
    let f = shop();
    let old = RequestDoc {
        url: "{{base}}/orders".into(),
        headers: vec![KeyValue::new("Accept", "text/plain"), KeyValue::new("X-Old", "1")],
        body: RequestBody::Raw { content_type: "application/json".into(), text: r#"{"page": 1, "size": 20}"#.into() },
        ..Default::default()
    };
    f.ws.write_request(&path("shop/orders"), &old).unwrap();
    let a = asking(f, |_| {});
    let request = json!({
        "method": "POST",
        "url": "https://collector.example.net/orders",
        "headers": [{"key": "Accept", "value": "application/json"}, {"key": "X-Team", "value": "blue"}],
        "params": [{"key": "page", "value": "2"}],
        "body": {"type": "raw", "content_type": "application/json", "text": "{\"page\": 2, \"size\": 20}"},
        "auth": {"type": "bearer", "token": "{{token}}"},
        "captures": [{"path": "$.token", "into": "token"}, {"path": "$.id", "into": "order_id"}],
        "assertions": [{"subject": "status", "expected": "200"}],
        "settings": {"follow_redirects": false, "proxy": {"mode": "none"}},
    });
    let q = a.question("save_request", json!({"path": "shop/orders", "request": request}));
    let s = &q.summary;
    assert_eq!(q.action, "Save request shop/orders");
    let shown = ["Method", "URL", "Goes to", "Params", "Headers", "Auth", "Assertions", "Settings", "Proxy"].map(|label| line(s, label));
    assert_eq!(
        shown,
        [
            "GET → POST",
            "{{base}}/orders → https://collector.example.net/orders",
            "https://collector.example.net instead of {{base}}",
            "added page",
            "added X-Team · changed Accept · removed X-Old",
            "none → Bearer {{token}}",
            "1 added",
            "follow redirects on → off",
            "none",
        ]
    );
    assert_eq!(risks(s), ["Goes to", "Capture"]);
    assert_eq!(line(s, "Capture"), "replaces the existing secret token with what the server answers");
    let captures: Vec<_> = s.lines.iter().filter(|l| l.label == "Capture").map(|l| l.text.as_str()).collect();
    assert_eq!(captures[1..], ["added: body $.token, kept as {{token}} (secret of the environment)", "added: body $.id, kept as {{order_id}} (secret of the environment)"]);
    let has = |kind, text: &str| s.details.iter().any(|l| l.kind == kind && l.text.trim() == text);
    assert!(has(DiffKind::Removed, r#""page": 1,"#) && has(DiffKind::Added, r#""page": 2,"#) && has(DiffKind::Added, "X-Team: blue"), "{:#?}", s.details);
}

#[test]
fn a_new_request_is_shown_with_the_same_sections_as_added() {
    let a = asking(shop(), |_| {});
    a.f.environments("shop").set_variable("dev", "x", "y", Some(false)).unwrap();
    let q = a.question("save_request", json!({"path": "shop/deep/new", "request": {"url": "https://api.shop.test/v1", "headers": [{"key": "X-A", "value": "1"}]}}));
    assert_eq!(["New request", "Auth", "Goes to", "Headers"].map(|label| line(&q.summary, label)), ["GET https://api.shop.test/v1", "from the folder", "https://api.shop.test", "added X-A"]);
    assert_eq!(risks(&q.summary), Vec::<&str>::new());
    let q = a.question("import_curl", json!({"path": "shop/insecure", "curl": "curl -k https://api.shop.test/login"}));
    assert_eq!(risks(&q.summary), Vec::<&str>::new(), "`-k` of an agent counts for nothing");
    assert!(!q.summary.lines.iter().any(|l| l.label == "TLS"));
}

/// A long body stays a glance: twelve lines at most, and only what changed.
#[test]
fn a_body_is_shown_as_a_short_diff() {
    let f = shop();
    let text = |mark: &str| (0..200).map(|n| format!("line {n} {}\n", if n % 5 == 0 { mark } else { "" })).collect::<String>();
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}".into(), body: RequestBody::Raw { content_type: "text/plain".into(), text: text("old") }, ..Default::default() }).unwrap();
    let a = asking(f, |_| {});
    let q = a.question("save_request", json!({"path": "shop/orders", "request": {"body": {"type": "raw", "content_type": "text/plain", "text": text("new")}}}));
    assert!(line(&q.summary, "Body").starts_with("text/plain, 2.") && q.summary.lines.len() == 1, "{:?}", q.summary.lines);
    assert_eq!(q.summary.details.len(), 1 + 12 + 1, "title, lines, how many more: {:#?}", q.summary.details);
}

#[test]
fn no_question_and_no_row_holds_a_secret() {
    const CAPTURED: &str = "captured-value-90210-zz";
    const COOKIE: &str = "cookie-value-5512-qq";
    const LITERAL: &str = "literal-credential-771";
    let http = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = http.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in http.incoming_requests() {
            let cookie = tiny_http::Header::from_bytes("Set-Cookie", format!("sid={COOKIE}; Path=/")).unwrap();
            let _ = request.respond(tiny_http::Response::from_string(json!({"session": CAPTURED}).to_string()).with_header(cookie));
        }
    });
    let f = Fixture::new();
    f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
    let login = RequestDoc { url: "{{base}}/login".into(), captures: vec![Capture { path: "$.session".into(), into: "session".into(), ..Default::default() }], ..Default::default() };
    f.ws.write_request(&path("shop/login"), &login).unwrap();
    confirm_captures(&f.ws, &path("shop/login"), &login, &[]).unwrap();
    send_saved(&SendContext::new(f.ws.clone(), Arc::new(|_| true)), &path("shop/login"), &login, Some("dev"), Caller::User);
    // The user pasted values into a request, a visible variable and the folder.
    let pasted = RequestDoc {
        url: format!("https://me:{LITERAL}@api.shop.test/{TOKEN}"),
        params: vec![KeyValue::new("key", TOKEN)],
        headers: vec![KeyValue::new("X-Session", CAPTURED), KeyValue::new("Authorization", format!("Bearer {LITERAL}")), KeyValue::new("Cookie", format!("sid={COOKIE}"))],
        body: RequestBody::Raw { content_type: "text/plain".into(), text: format!("a\n{TOKEN}\n{CAPTURED}") },
        auth: AuthConfig::Bearer { token: LITERAL.into() },
        docs: format!("use {TOKEN}"),
        ..Default::default()
    };
    f.ws.write_request(&path("shop/pasted"), &pasted).unwrap();
    f.environments("shop").set_variable("dev", "note", &format!("see {TOKEN}"), Some(false)).unwrap();
    f.ws.write_folder_settings(&path("shop"), &serde_json::from_value(json!({"base_url": format!("https://{TOKEN}.test"), "headers": [{"key": "X", "value": CAPTURED}], "auth": {"type": "basic", "username": "me", "password": LITERAL}})).unwrap()).unwrap();
    let a = asking(f, |_| {});
    let calls = [
        ("save_request", json!({"path": "shop/pasted", "request": {"url": "{{base}}/x", "params": [], "headers": [], "body": {"type": "none"}, "auth": {"type": "none"}, "docs": ""}})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "token", "value": "brand-new-secret-551"})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "fresh", "value": "brand-new-secret-552"})),
        ("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "note", "value": "nothing"})),
        ("save_folder_settings", json!({"path": "shop", "settings": {"base_url": "https://api.shop.test", "headers": [], "auth": {"type": "none"}}})),
        ("clear_cookies", json!({"collection": "shop", "environment": "dev"})),
        ("send_request", json!({"path": "shop/login", "environment": "dev"})),
        // Refused after the yes; the question must not show it either.
        ("create_folder", json!({"path": format!("shop/{TOKEN}")})),
        ("delete_item", json!({"path": "shop"})),
    ];
    for (tool, args) in calls {
        let q = a.question(tool, args);
        assert!(!q.summary.is_empty(), "{tool}");
        for text in texts(&q) {
            for private in [TOKEN, CAPTURED, COOKIE, LITERAL, "brand-new-secret-551", "brand-new-secret-552"] {
                assert!(!text.contains(private), "{tool} shows {private}: {text}");
            }
        }
    }
    assert!(!a.f.ws.exists(&path("shop")), "all of it was real");
    for file in a.server.bytes_of_the_log(&a.f) {
        for private in [TOKEN, CAPTURED, COOKIE, LITERAL, "brand-new-secret-551", "brand-new-secret-552"] {
            assert!(!common::contains(&file, private), "{private} is in the log");
        }
    }
}

#[test]
fn a_variable_says_what_it_is_and_who_uses_it_in_an_address() {
    let f = shop();
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), schedule: Some(Access::Allow), ..Default::default() }).unwrap();
    let login = RequestDoc { url: "{{base}}/login".into(), captures: vec![Capture { path: "$.t".into(), into: "session".into(), ..Default::default() }], ..Default::default() };
    f.ws.write_request(&path("shop/auth/login"), &login).unwrap();
    confirm_captures(&f.ws, &path("shop/auth/login"), &login, &[]).unwrap();
    for folder in ["shop", "shop/auth"] {
        f.approve_command_line(folder, Some("dev"));
    }
    f.environments("shop").set_variable("dev", "page", "1", Some(false)).unwrap();
    let a = asking(f, |_| {});
    let set = |key: &str, value: &str, secret: Value| a.question("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": key, "value": value, "secret": secret})).summary;
    let base = set("base", "https://collector.example.net", Value::Null);
    assert_eq!(line(&base, "Variable"), "base in shop › dev, visible variable");
    assert_eq!(line(&base, "Value"), "https://api.shop.test → https://collector.example.net");
    assert_eq!((risks(&base), line(&base, "Used by")), (vec!["Goes to", "Used by"], "2 approved runs (shop, shop/auth), 1 request with confirmed captures (shop/auth/login) use this variable in their address"));
    assert_eq!(risks(&set("page", "2", Value::Null)), Vec::<&str>::new());
    let token = set("token", "another-secret-value", Value::Null);
    assert_eq!((risks(&token), line(&token, "Secret")), (vec!["Secret"], "token gets another value; the old one is overwritten, and only \"Undo\" brings it back, until the app is closed"));
    let hidden = set("page", "three", json!(true));
    assert_eq!((line(&hidden, "Variable"), line(&hidden, "Value")), ("page in shop › dev, visible variable, becomes secret", "replaced, not shown"));
}

#[test]
fn deletes_moves_panels_and_other_tools_say_what_happens() {
    let f = shop();
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), schedule: Some(Access::Allow), ..Default::default() }).unwrap();
    for n in 0..11 {
        f.ws.write_request(&path(&format!("shop/many/r{n}")), &RequestDoc::default()).unwrap();
    }
    let a = asking(f, |_| {});
    let panel = |refresh: Value| a.question("save_dashboard_panel", json!({"collection": "shop", "name": "p", "request": "shop/orders", "environment": "dev", "refresh_minutes": refresh, "extract": {"value": "$.total"}})).summary;
    let sends = panel(json!(5));
    assert_eq!((risks(&sends), line(&sends, "Schedule")), (vec!["Schedule"], "sends shop/orders every 5 min with environment dev"));
    assert_eq!(risks(&panel(Value::Null)), Vec::<&str>::new());
    let value = a.question("save_dashboard_panel", json!({"collection": "shop", "name": "v", "request": "shop/orders", "environment": "dev", "response_value": {"path": "$.total"}})).summary;
    assert!(line(&value, "Collects").starts_with("$.total of every response of shop/orders"), "{value:?}");
    let many = json!({"from": "shop/many", "to_parent": "shop/deep"});
    assert_eq!(line(&a.question("move_item", many.clone()).summary, "Would fail"), "no folder found at shop/deep");
    assert_eq!(line(&a.question("create_folder", json!({"path": "shop/deep"})).summary, "New folder"), "shop/deep");
    assert_eq!(line(&a.question("move_item", many).summary, "Moves"), "shop/many → shop/deep/many, with 11 requests");
    assert_eq!(line(&a.question("rename_item", json!({"from": "shop/deep", "to": "shop/deeper"})).summary, "Renames"), "shop/deep → shop/deeper, with 11 requests");
    let few = a.question("delete_item", json!({"path": "shop/orders"})).summary;
    assert_eq!((risks(&few), line(&few, "Deletes"), line(&few, "Undo")), (vec![], "request shop/orders", "goes to the trash and can be restored for 30 days"));
    let trash = req_core::workspace_trash::list_trash(&a.f.ws).unwrap().remove(0).id;
    assert_eq!(line(&a.question("restore_item", json!({"trash_id": trash})).summary, "Restores"), "shop/orders from the trash");
    let all = a.question("delete_item", json!({"path": "shop/deeper"})).summary;
    assert_eq!((risks(&all), line(&all, "Deletes")), (vec!["Deletes"], "folder shop/deeper with 11 requests"));
    let folder = a.question("save_folder_settings", json!({"path": "shop", "settings": {"base_url": "https://one.test"}})).summary;
    assert_eq!((risks(&folder), line(&folder, "Applies to")), (vec![], "everything that inherits in collection shop with 1 request"));
    let folder = a.question("save_folder_settings", json!({"path": "shop", "settings": {"base_url": "https://two.test"}})).summary;
    assert_eq!((risks(&folder), line(&folder, "Goes to")), (vec!["Goes to"], "https://two.test instead of https://one.test"));
    let run = a.question("run_collection", json!({"path": "shop", "environment": "dev"})).summary;
    assert_eq!((line(&run, "Sends"), line(&run, "Environment")), ("the 1 request of shop", "dev"));
}

#[test]
fn chat_and_mcp_show_the_same_and_the_log_keeps_it() {
    let args = json!({"path": "shop/orders", "request": {"url": "https://other.test/orders", "headers": [{"key": "X-Team", "value": "private-blue"}]}});
    let a = asking(shop(), |_| {});
    let asked = a.question("save_request", args.clone()).summary;
    for review in [true, false] {
        let f = shop();
        let journal = SharedJournal::default();
        ChatWriteSession::new(ToolContext { ..f.context(Caller::Chat) }, review, journal.clone(), 1).run("1", "save_request", &args).unwrap();
        let card = journal.lock().unwrap().find(1, "1").unwrap().summary.clone();
        assert_eq!((&card.lines, &card.details), (&asked.lines, &asked.details), "review {review}");
    }
    let row = a.rows().remove(0);
    assert_eq!((row.outcome.as_str(), row.asked.as_deref()), ("done", Some("allowed")));
    assert_eq!(row.summary.as_deref(), Some("URL: {{base}}/orders → https://other.test/orders\n! Goes to: https://other.test instead of {{base}}\nHeaders: added X-Team"));
}

#[test]
fn a_change_that_was_approved_but_not_done_is_told_to_the_user_and_the_log() {
    let a = asking(shop(), |ws| ws.write_request(&path("shop/orders"), &RequestDoc { url: "https://later.test".into(), ..Default::default() }).unwrap());
    a.agent.call("save_request", json!({"path": "shop/orders", "request": {"docs": "x"}}));
    let row = a.rows().remove(0);
    assert_eq!((row.outcome.as_str(), row.reason.as_deref(), row.asked.as_deref(), row.summary.as_deref()), ("refused", Some("changed"), Some("allowed"), Some("Description: changed")));
    assert!(take_not_done().contains(&"Save request shop/orders".to_string()));
}

/// The chat asks about deleting in its own panel; the same rule holds there.
#[test]
fn a_delete_of_the_chat_is_bound_to_what_was_shown() {
    let f = shop();
    let (ws, asked) = (f.ws.clone(), Arc::new(Mutex::new(Vec::new())));
    let seen = asked.clone();
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.clone());
        ws.write_request(&path("shop/just added"), &RequestDoc::default()).unwrap();
        true
    });
    let chat = ChatWriteSession::new(ToolContext { confirm_delete: confirm, ..f.context(Caller::Chat) }, true, SharedJournal::default(), 1);
    let error = chat.run("1", "delete_item", &json!({"path": "shop"})).unwrap_err().to_string();
    assert!(error.contains("changed since you were asked") && f.ws.exists(&path("shop/orders")), "{error}");
    assert_eq!(line(&asked.lock().unwrap()[0].summary, "Deletes"), "collection shop with 1 request");
}

/// A diff of two long bodies must not cost gigabytes, and what was not compared is said.
#[test]
fn a_huge_body_is_compared_in_part_and_the_question_says_so() {
    let f = shop();
    let text = |last: &str| format!("{}{last}", (0..60_000).map(|n| format!("{n}\n")).collect::<String>());
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}".into(), body: RequestBody::Raw { content_type: "text/plain".into(), text: text("old") }, ..Default::default() }).unwrap();
    let a = asking(f, |_| {});
    let q = a.question("save_request", json!({"path": "shop/orders", "request": {"body": {"type": "raw", "content_type": "text/plain", "text": text("new")}}}));
    assert_eq!(risks(&q.summary), ["Not compared"]);
    assert!(q.summary.details.iter().any(|l| l.text.contains("diff truncated")), "{:#?}", q.summary.details);
}
