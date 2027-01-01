//! The agent activity log: one row per tool call of the chat or an MCP agent, with what it changes and
//! never with a secret or the value of a header, body or field. Real server, real write session, real log file; rows are read back from SQLite.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN, path};
use mcp_common::{Agent, Server};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::agent_activity_log::{ActivityFilter, ActivityRow};
use req_core::agent_call_trail::note_timed_out;
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::chat_change_journal::ChangeJournal;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::command_line_run::USAGE;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::request_captures::Capture;
use req_core::capture_approvals::confirm_captures;
use req_core::send_gateway::{SendContext, send_saved};
use req_core::request_model::RequestDoc;
use rusqlite::Connection;
use serde_json::json;
use std::sync::{Arc, Mutex};

const ALL: McpPermissions = McpPermissions { read: Access::Allow, write: Access::Allow, send: Access::Allow, delete: Access::Allow };

fn shop() -> Fixture {
    let (base, port, _) = common::echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), ..Default::default() }).unwrap();
    f.ws.write_request(&common::path("shop/ping"), &RequestDoc { url: "{{base}}/ping".into(), ..Default::default() }).unwrap();
    f
}

/// `(tool, tool_group, target, outcome, reason, summary)`, oldest first.
fn rows(f: &Fixture, server: &Server) -> Vec<[String; 6]> {
    server.log.flush();
    let connection = Connection::open(f.dir.join("log.sqlite")).unwrap();
    let mut statement = connection.prepare("SELECT tool, tool_group, target, outcome, reason, summary FROM agent_activity ORDER BY id").unwrap();
    let text = |row: &rusqlite::Row, at| row.get::<_, Option<String>>(at).unwrap().unwrap_or_default();
    statement.query_map([], |row| Ok([0, 1, 2, 3, 4, 5].map(|at| text(row, at)))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn every_call_leaves_a_row_with_names_and_no_values() {
    let f = shop();
    let server = Server::start(&f, ALL);
    let agent = Agent::connect(&server, json!({"name": "Claude Code", "version": "2.1"}));
    let headers = json!([{"key": "X-One", "value": "harmless-but-private"}, {"key": "X-Two", "value": "b"}]);
    let request = json!({"url": "{{base}}/orders", "headers": headers, "body": {"type": "raw", "text": "body-text-7731"}});
    assert!(!agent.call("save_request", json!({"path": "shop/orders", "request": request})).1);
    assert!(!agent.call("set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "api_key", "value": "brand-new-secret-551"})).1);
    assert!(!agent.call("rename_item", json!({"from": "shop/orders", "to": "shop/all orders"})).1);
    assert!(agent.call("read_request", json!({"path": "shop/nothing"})).1);
    assert!(agent.call("read_request", json!({"path": format!("shop/{TOKEN}")})).1);
    let found = rows(&f, &server);
    let row = |values: [&str; 6]| values.map(String::from);
    assert_eq!(found[0], row(["save_request", "Write", "shop/orders", "done", "", "New request: GET {{base}}/orders\nAuth: from the folder\nGoes to: {{base}}\nHeaders: added X-One, X-Two\nBody: none → text, 14 bytes"]));
    assert_eq!(found[1], row(["set_environment_variable", "Write", "shop · environment dev", "done", "", "Variable: api_key in shop › dev, new secret variable\nValue: not shown"]));
    assert_eq!(found[2], row(["rename_item", "Write", "shop/orders → shop/all orders", "done", "", "Renames: shop/orders → shop/all orders"]));
    assert_eq!(found[3], row(["read_request", "Read", "shop/nothing", "failed", "", ""]));
    assert_eq!(found[4], row(["read_request", "Read", "", "refused", "secret_in_arguments", ""]), "nothing of what held the secret");
    for private in [TOKEN, "brand-new-secret-551", "harmless-but-private", "body-text-7731"] {
        assert!(!server.bytes_of_the_log(&f).iter().any(|file| common::contains(file, private)), "{private}");
    }
}

/// The message about it can be missed or pushed out by others; the log, which no agent reads, keeps it every time.
#[test]
fn storing_a_value_that_is_a_secret_already_is_noted_for_the_user() {
    let f = shop();
    let server = Server::start(&f, ALL);
    let agent = Agent::connect(&server, json!({"name": "Claude Code", "version": "2.1"}));
    for (key, value) in [("copy", TOKEN), ("again", TOKEN), ("other", "nobody-knows-this-one")] {
        let (text, failed) = agent.call("set_environment_variable", json!({"collection": "shop", "environment": "qa", "key": key, "value": value}));
        assert!(!failed && !text.contains("already"), "{text}");
    }
    let summaries: Vec<String> = rows(&f, &server).into_iter().map(|row| row[5].clone()).collect();
    let known = "\n! Known value: already the secret token of collection shop";
    assert!(summaries[0].ends_with(known) && summaries[1].ends_with(known) && !summaries[2].contains("Known value"), "{summaries:?}");
    assert!(!server.bytes_of_the_log(&f).iter().any(|file| common::contains(file, TOKEN)));
}

/// Newest last.
fn activity(log: &RequestLog) -> Vec<ActivityRow> {
    log.flush();
    let mut rows = log.agent_activity(&ActivityFilter::default(), 100).unwrap();
    rows.reverse();
    rows
}

fn told(row: &ActivityRow) -> (&str, Option<&str>, Option<&str>) {
    (&row.outcome, row.reason.as_deref(), row.asked.as_deref())
}

fn chat(f: &Fixture, log: &Arc<RequestLog>, review: bool, journal: &SharedJournal, turn: u64) -> ChatWriteSession {
    ChatWriteSession::new(ToolContext { log: Some(log.clone()), ..f.context(Caller::Chat) }, review, journal.clone(), turn)
}

#[test]
fn refused_and_unanswered_calls_are_recorded() {
    let f = shop();
    let answers = Arc::new(Mutex::new(vec!["time", "no", "yes"]));
    let options = McpServerOptions {
        permissions: McpPermissions { read: Access::Deny, write: Access::Ask, send: Access::Allow, delete: Access::Allow },
        confirm: Arc::new(move |_| match answers.lock().unwrap().pop().unwrap() {
            "yes" => true,
            "time" => {
                note_timed_out();
                false
            }
            _ => false,
        }),
        ..McpServerOptions::new(0, "t")
    };
    let server = Server::start_with(&f, options, |ctx| ctx);
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    assert!(agent.call("read_request", json!({"path": "shop/ping"})).1);
    for wanted in ["shop/a", "shop/b", "shop/c"] {
        agent.call("create_folder", json!({"path": wanted}));
    }
    // The policy of the environment asks; the fixture answers no.
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Ask), ..Default::default() }).unwrap();
    agent.call("send_request", json!({"path": "shop/ping", "environment": "dev"}));
    f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Deny), ..Default::default() }).unwrap();
    agent.call("send_request", json!({"path": "shop/ping", "environment": "dev"}));
    let rows = activity(&server.log);
    let found: Vec<_> = rows.iter().map(told).collect();
    assert_eq!(
        found,
        [
            ("refused", Some("permission"), None),
            ("done", None, Some("allowed")),
            ("refused", Some("user_denied"), Some("denied")),
            ("refused", Some("timed_out"), Some("timed_out")),
            ("refused", Some("user_denied"), Some("denied")),
            ("refused", Some("policy"), None),
        ]
    );
    assert!(rows.iter().all(|row| row.caller == "mcp" && row.client.as_deref() == Some("Cursor") && row.session == rows[0].session));
    let id = agent.session.unwrap();
    assert!(rows[0].session.is_some() && !server.bytes_of_the_log(&f).iter().any(|file| common::contains(file, &id)), "the id of the session is not kept");
}

#[test]
fn a_send_points_at_its_row_in_the_request_log() {
    let f = shop();
    let server = Server::start(&f, ALL);
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    agent.call("list_items", json!({}));
    agent.call("send_request", json!({"path": "shop/ping", "environment": "dev"}));
    agent.call("run_collection", json!({"path": "shop", "environment": "dev"}));
    let (rows, sends) = (activity(&server.log), server.log.query(&LogFilter::default(), 10, 0).unwrap());
    assert_eq!(sends.len(), 2);
    let (run, single) = (&sends[0], &sends[1]);
    assert_eq!((rows[0].log_id, rows[1].log_id, rows[2].log_id), (None, Some(single.id), Some(run.id)));
    assert_eq!(rows[2].summary.as_deref(), Some("1 passed, 0 failed"));
    assert!(rows[2].run_id.is_some() && rows[2].run_id == run.run_id, "{:?}", rows[2]);
    let back = |id, run: Option<&str>| server.log.activity_of_send(id, run).unwrap().map(|row| row.id);
    assert_eq!((back(single.id, None), back(run.id, run.run_id.as_deref()), back(999, None)), (Some(rows[1].id), Some(rows[2].id), None));
}

#[test]
fn a_captured_value_is_in_no_row() {
    const CAPTURED: &str = "captured-value-90210-zz";
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || server.incoming_requests().for_each(|request| drop(request.respond(tiny_http::Response::from_string(json!({"session": CAPTURED}).to_string())))));
    let f = Fixture::new();
    f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let login = RequestDoc { url: "{{base}}/login".into(), captures: vec![Capture { path: "$.session".into(), into: "session".into(), ..Default::default() }], ..Default::default() };
    confirm_captures(&f.ws, &path("shop/login"), &login, &[]).unwrap();
    let mut sender = SendContext::new(f.ws.clone(), Arc::new(|_| true));
    sender.log = Some(log.clone());
    send_saved(&sender, &path("shop/login"), &login, Some("dev"), Caller::User);
    assert!(f.environments("shop").load("dev").unwrap().variables.iter().any(|v| v.key == "session" && v.value == CAPTURED));
    let journal: SharedJournal = Arc::new(Mutex::new(ChangeJournal::default()));
    let chat = chat(&f, &log, false, &journal, 1);
    for text in [CAPTURED, TOKEN] {
        assert!(chat.run("1", "create_folder", &json!({"path": format!("shop/{text}")})).is_err());
        let _ = chat.run("2", text, &json!({}));
        let _ = chat.run_external(&format!("mcp__{text}__{text}"), &json!({"note": text}), &(Arc::new(|_: &_| true) as _), |_| Ok(json!({})));
    }
    assert_eq!(activity(&log).len(), 6);
    let server_files = std::fs::read_dir(&f.dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("log.sqlite"));
    for file in server_files.map(|e| std::fs::read(e.path()).unwrap()) {
        assert!(!common::contains(&file, CAPTURED) && !common::contains(&file, TOKEN));
    }
}

#[test]
fn the_calls_of_a_chat_turn_belong_together_and_the_turn_can_be_undone() {
    let f = shop();
    let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
    let journal: SharedJournal = Arc::new(Mutex::new(ChangeJournal::default()));
    let first = chat(&f, &log, false, &journal, 1);
    first.run("1", "create_folder", &json!({"path": "shop/one"})).unwrap();
    first.run("2", "list_items", &json!({})).unwrap();
    first.run_external("mcp__files__search", &json!({"q": "x"}), &(Arc::new(|_: &_| false) as _), |ask| {
        let question = req_core::mcp_action_question::ActionQuestion { caller: Caller::Chat, client: None, project: None, action: "Call".into(), deletes: false, session_group: None, summary: Default::default() };
        anyhow::ensure!(ask(&question), "not confirmed");
        Ok(json!({}))
    }).unwrap_err();
    chat(&f, &log, true, &journal, 2).run("3", "create_folder", &json!({"path": "shop/two"})).unwrap();
    let rows = activity(&log);
    let id = journal.lock().unwrap().id().to_string();
    assert!(rows.iter().all(|row| row.caller == "chat" && row.journal.as_ref() == Some(&id) && row.client.is_none()));
    assert_eq!(rows.iter().map(|row| (row.turn.unwrap(), row.outcome.as_str())).collect::<Vec<_>>(), [(1, "done"), (1, "done"), (1, "refused"), (2, "proposed")]);
    assert_eq!((rows[2].tool.as_str(), rows[2].group.as_str(), rows[2].target.as_deref()), ("search", "External", Some("MCP server files")));
    let mut journal = journal.lock().unwrap();
    assert!(journal.can_undo(1));
    journal.undo_turn(1, &f.ws);
    assert!(!f.ws.exists(&path("shop/one")) && !journal.can_undo(1));
}

#[test]
fn a_write_over_mcp_can_be_taken_back_on_its_own() {
    let f = shop();
    // Another server for a request is asked about, also with "Write" on Allow.
    let options = McpServerOptions { permissions: ALL, confirm: Arc::new(|_| true), ..McpServerOptions::new(0, "t") };
    let journal = options.journal.clone();
    let server = Server::start_with(&f, options, |ctx| ctx);
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    agent.call("save_request", json!({"path": "shop/ping", "request": {"url": "https://changed.test/"}}));
    agent.call("delete_item", json!({"path": "shop/ping"}));
    agent.call("read_request", json!({"path": "shop/ping"}));
    let rows = activity(&server.log);
    let turns: Vec<_> = rows.iter().map(|row| row.turn).collect();
    assert!(turns[0].is_some() && turns[1].is_some() && turns[0] != turns[1] && turns[2].is_none(), "{rows:?}");
    // The fixture says no to the server's own question about deleting only where it is asked; here it was allowed.
    assert!(!f.ws.exists(&path("shop/ping")));
    let mut journal = journal.lock().unwrap();
    assert_eq!(rows[0].journal.as_deref(), Some(journal.id()));
    journal.undo_turn(turns[1].unwrap(), &f.ws);
    assert_eq!(f.ws.read_request(&path("shop/ping")).unwrap().url, "https://changed.test/");
    journal.undo_turn(turns[0].unwrap(), &f.ws);
    assert_eq!(f.ws.read_request(&path("shop/ping")).unwrap().url, "{{base}}/ping");
}

/// The file as it was before there was an activity log.
#[test]
fn an_older_log_file_gets_the_table() {
    let f = shop();
    let file = f.dir.join("log.sqlite");
    drop(RequestLog::open(&file).unwrap());
    let old = Connection::open(&file).unwrap();
    old.execute_batch("DROP TABLE agent_activity; INSERT INTO metric_sample (panel, at_ms, x, y) VALUES ('shop/orders', 5, 'mon', 3.5);").unwrap();
    drop(old);
    for expected in [1, 2] {
        let server = Server::start(&f, ALL);
        Agent::without_session(&server).call("list_items", json!({}));
        assert_eq!(activity(&server.log).len(), expected);
        server.log.take_over_old_samples(&ProjectKey::of(&f.ws), "shop/orders").unwrap();
        assert_eq!(server.log.latest_samples(&ProjectKey::of(&f.ws), "shop/orders").unwrap().len(), 1, "what was there stays");
    }
}

#[test]
fn clearing_the_request_log_keeps_the_activity_and_both_age_alike() {
    let f = shop();
    let server = Server::start(&f, ALL);
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    for _ in 0..3 {
        agent.call("send_request", json!({"path": "shop/ping", "environment": "dev"}));
    }
    server.log.flush();
    server.log.clear().unwrap();
    assert_eq!((server.log.query(&LogFilter::default(), 10, 0).unwrap().len(), activity(&server.log).len()), (0, 3));
    let db = Connection::open(f.dir.join("log.sqlite")).unwrap();
    db.execute("UPDATE agent_activity SET at_ms = 5 WHERE id = 1", []).unwrap();
    server.log.prune(86_400_000, u64::MAX).unwrap();
    assert_eq!(activity(&server.log).len(), 2, "the old one is gone");
    server.log.prune(86_400_000, 1).unwrap();
    assert_eq!(activity(&server.log).len(), 0, "the size limit counts for it too, and it ends");
    agent.call("list_items", json!({}));
    assert_eq!(activity(&server.log).len(), 1);
    server.log.clear_agent_activity().unwrap();
    assert_eq!(activity(&server.log).len(), 0);
}

#[test]
fn no_tool_and_no_option_reaches_the_activity_log() {
    const MARK: &str = "sentinel-of-another-agent";
    let definitions = default_registry().definitions().to_string().to_lowercase();
    for word in ["activity", "agent_activity", "audit", "clear_log"] {
        assert!(!definitions.contains(word), "a tool mentions {word}");
    }
    let options = USAGE.split_whitespace().filter(|word| word.starts_with("--")).collect::<Vec<_>>().join(" ");
    assert!(!["activity", "log", "clear", "audit"].iter().any(|word| options.contains(word)), "{options}");
    let f = shop();
    let server = Server::start(&f, ALL);
    Agent::connect(&server, json!({"name": MARK})).call("read_request", json!({"path": format!("shop/{MARK}")}));
    assert_eq!(activity(&server.log)[0].client.as_deref(), Some(MARK));
    // A folder that says how the log is to be kept is not listened to.
    std::fs::write(f.ws.root().join("agent_activity.json"), r#"{"clear": true, "enabled": false}"#).unwrap();
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    let names = default_registry().names();
    for name in &names {
        let (text, _) = agent.call(name, json!({"path": "agent_activity", "collection": "agent_activity", "name": "agent_activity", "id": "agent_activity", "clear": true, "activity": true, "table": "agent_activity"}));
        assert!(!text.contains(MARK), "{name}: {text}");
        let (text, _) = agent.call(name, json!({}));
        assert!(!text.contains(MARK), "{name}: {text}");
    }
    assert_eq!(activity(&server.log).len().min(100), (1 + 2 * names.len()).min(100), "every call is there, none is gone");
}

/// Whoever reads or clears it from another place has to come by here: only the views of the user do.
#[test]
fn only_the_users_views_read_the_activity_log() {
    fn add_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            if entry.is_dir() { add_files(&entry, found) } else { found.push(entry) }
        }
    }
    let mut files = Vec::new();
    add_files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    for call in [".agent_activity(", ".count_agent_activity(", ".activity_of_send(", ".clear_agent_activity(", "FROM agent_activity"] {
        let calling: Vec<_> = files.iter().filter(|file| std::fs::read_to_string(file).unwrap().contains(call)).map(|file| file.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert!(calling.iter().all(|file| file == "agent_activity_log.rs" || (file == "request_log_maintenance.rs" && call.starts_with("FROM"))), "{call}: {calling:?}");
    }
}
