//! What chat tools changed can be reviewed, applied, discarded and undone, on real folders: create,
//! overwrite, rename, move, delete and environment variables.

use req_core::api_tool_registry::ToolContext;
use req_core::chat_change_journal::{ChangeJournal, ChangeState};
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::llm_chat_agent_loop::mark_tool_result;
use req_core::request_model::RequestDoc;
use req_core::text_diff::DiffKind;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn workspace(tag: &str) -> Workspace {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("req-chat-journal-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    Workspace::open(dir.join("ws")).unwrap().with_data_dir(dir.join("data"))
}

fn path(text: &str) -> ItemPath {
    ItemPath::parse(text).unwrap()
}

fn doc(url: &str) -> RequestDoc {
    RequestDoc { method: "GET".into(), url: url.into(), ..Default::default() }
}

fn session(ws: &Workspace, review: bool, journal: &SharedJournal, turn: u64) -> ChatWriteSession {
    let ctx = ToolContext {
        workspace: ws.clone(),
        environments: Default::default(),
        confirm_delete: Arc::new(|_| true),
        caller: req_core::caller_policy::Caller::Chat,
        confirm_send: Arc::new(|_| false),
        log: None,
        cancel: None,
        agent: Default::default(),
    };
    ChatWriteSession::new(ctx, review, journal.clone(), turn)
}

fn journal() -> SharedJournal {
    Arc::new(Mutex::new(ChangeJournal::default()))
}

fn entry_id(journal: &SharedJournal, turn: u64, call: &str) -> u64 {
    journal.lock().unwrap().find(turn, call).unwrap().id
}

fn save(session: &ChatWriteSession, call: &str, item: &str, url: &str) -> Value {
    session.run(call, "save_request", &json!({"path": item, "request": {"url": url}})).unwrap()
}

#[test]
fn undo_turn_puts_back_everything_the_turn_changed() {
    let ws = workspace("undo");
    ws.write_request(&path("shop/old"), &doc("http://a")).unwrap();
    ws.write_request(&path("shop/gone"), &doc("http://g")).unwrap();
    let journal = journal();
    let chat = session(&ws, false, &journal, 1);
    save(&chat, "1", "shop/old", "http://changed");
    save(&chat, "2", "shop/new/deep/created", "http://c");
    chat.run("3", "rename_item", &json!({"from": "shop/old", "to": "shop/renamed"})).unwrap();
    chat.run("4", "delete_item", &json!({"path": "shop/gone"})).unwrap();
    chat.run("5", "create_folder", &json!({"path": "other"})).unwrap();
    assert!(ws.exists(&path("shop/renamed")) && !ws.exists(&path("shop/gone")));

    let report = journal.lock().unwrap().undo_turn(1, &ws);

    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(report.undone, ["5", "4", "3", "2", "1"]);
    assert_eq!(ws.read_request(&path("shop/old")).unwrap().url, "http://a");
    assert_eq!(ws.read_request(&path("shop/gone")).unwrap().url, "http://g");
    for gone in ["shop/renamed", "shop/new", "other"] {
        assert!(!ws.exists(&path(gone)), "{gone} should be gone");
    }
    assert!(!journal.lock().unwrap().can_undo(1));
}

#[test]
fn undo_leaves_a_file_the_user_edited_since() {
    let ws = workspace("conflict");
    let journal = journal();
    let chat = session(&ws, false, &journal, 1);
    save(&chat, "1", "shop/a", "http://ai");
    save(&chat, "2", "shop/b", "http://ai");
    ws.write_request(&path("shop/a"), &doc("http://mine")).unwrap();

    let report = journal.lock().unwrap().undo_turn(1, &ws);

    assert_eq!((report.undone, report.skipped.len()), (vec!["2".to_string()], 1));
    assert_eq!(ws.read_request(&path("shop/a")).unwrap().url, "http://mine");
    assert!(!ws.exists(&path("shop/b")));
}

#[test]
fn review_mode_writes_nothing_until_applied_and_later_tools_see_the_staged_state() {
    let ws = workspace("review");
    ws.write_request(&path("shop/list"), &doc("http://before")).unwrap();
    let journal = journal();
    let chat = session(&ws, true, &journal, 1);

    let saved = save(&chat, "1", "shop/list", "http://after");
    assert!(saved["review"].as_str().unwrap().starts_with("staged"));
    save(&chat, "2", "new/thing", "http://n");
    chat.run("3", "rename_item", &json!({"from": "new/thing", "to": "new/renamed"})).unwrap();
    let read = chat.run("4", "read_request", &json!({"path": "shop/list"})).unwrap();
    assert_eq!(read["request"]["url"], "http://after");
    assert!(chat.run("5", "list_items", &json!({})).unwrap().to_string().contains("new/renamed"));
    assert_eq!(ws.read_request(&path("shop/list")).unwrap().url, "http://before");
    assert!(!ws.exists(&path("new")));

    // The next turn starts from the staged state too.
    let next = session(&ws, true, &journal, 2);
    assert!(next.run("6", "list_items", &json!({})).unwrap().to_string().contains("new/renamed"));

    // Applying the rename applies the save it builds on, and nothing else.
    let id = entry_id(&journal, 1, "3");
    assert_eq!(journal.lock().unwrap().apply(id, &ws).unwrap(), ["2", "3"]);
    assert!(ws.exists(&path("new/renamed")));
    assert_eq!(ws.read_request(&path("shop/list")).unwrap().url, "http://before");
    let summary = journal.lock().unwrap().find(1, "1").unwrap().summary.clone();
    assert!(summary.lines.iter().any(|l| l.label == "URL" && l.text == "http://before → http://after"), "{summary:?}");
    assert!(summary.details.iter().any(|l| l.kind == DiffKind::Removed && l.text.contains("http://before")));
    assert!(summary.details.iter().any(|l| l.kind == DiffKind::Added && l.text.contains("http://after")));

    let id = entry_id(&journal, 1, "1");
    assert_eq!(journal.lock().unwrap().discard(id).unwrap(), ["1"]);
    assert_eq!(ws.read_request(&path("shop/list")).unwrap().url, "http://before");
    assert!(journal.lock().unwrap().apply(id, &ws).is_err(), "a discarded change cannot be applied");
    let left = std::fs::read_dir(ws.data_dir().join("chat-staging")).map_or(0, |d| d.count());
    assert_eq!(left, 2, "each session holds its review copy until it is dropped");
    drop((chat, next));
    assert_eq!(std::fs::read_dir(ws.data_dir().join("chat-staging")).unwrap().count(), 0);
}

#[test]
fn discarding_drops_what_was_built_on_it_and_apply_all_writes_the_rest() {
    let ws = workspace("discard");
    let journal = journal();
    let chat = session(&ws, true, &journal, 1);
    chat.run("1", "create_folder", &json!({"path": "shop"})).unwrap();
    save(&chat, "2", "shop/a", "http://a");
    save(&chat, "3", "other/b", "http://b");
    let id = entry_id(&journal, 1, "1");
    assert_eq!(journal.lock().unwrap().discard(id).unwrap(), ["1", "2"]);
    let (applied, errors) = journal.lock().unwrap().apply_all(&ws);
    assert_eq!((applied, errors.len()), (vec!["3".to_string()], 0));
    assert!(!ws.exists(&path("shop")) && ws.exists(&path("other/b")));
}

#[test]
fn a_staged_change_does_not_overwrite_a_newer_edit() {
    let ws = workspace("stale");
    ws.write_request(&path("shop/a"), &doc("http://before")).unwrap();
    let journal = journal();
    save(&session(&ws, true, &journal, 1), "1", "shop/a", "http://ai");
    ws.write_request(&path("shop/a"), &doc("http://mine")).unwrap();
    let id = entry_id(&journal, 1, "1");
    assert!(journal.lock().unwrap().apply(id, &ws).is_err());
    assert_eq!(journal.lock().unwrap().entry(id).unwrap().state, ChangeState::Pending);
    assert_eq!(ws.read_request(&path("shop/a")).unwrap().url, "http://mine");
}

#[test]
fn environment_variables_are_staged_applied_and_undone_without_showing_secrets() {
    let ws = workspace("env");
    ws.create_folder(&path("shop")).unwrap();
    let store = CollectionEnvironments::open(&ws, "shop").unwrap();
    let variables = vec![EnvVar::new("token", "old-secret-value")];
    store.save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let journal = journal();
    let chat = session(&ws, true, &journal, 1);
    let args = json!({"collection": "shop", "environment": "dev", "key": "token", "value": "new-secret-value"});
    let result = chat.run("1", "set_environment_variable", &args).unwrap();
    assert_eq!(result["saved"], false);
    assert_eq!(store.load("dev").unwrap().variables[0].value, "old-secret-value");
    let summary = journal.lock().unwrap().find(1, "1").unwrap().summary.clone();
    assert!(!format!("{summary:?}").contains("secret-value") && summary.lines.iter().any(|l| l.risk && l.label == "Secret"));

    let id = entry_id(&journal, 1, "1");
    journal.lock().unwrap().apply(id, &ws).unwrap();
    assert_eq!(store.load("dev").unwrap().variables[0].value, "new-secret-value");
    assert!(journal.lock().unwrap().undo_turn(1, &ws).skipped.is_empty());
    assert_eq!(store.load("dev").unwrap().variables[0].value, "old-secret-value");
}

#[test]
fn a_renamed_collection_keeps_its_secrets_through_apply_and_undo_and_stays_in_its_workspace() {
    let ws = workspace("vault");
    ws.create_folder(&path("shop")).unwrap();
    let variables = vec![EnvVar::new("token", "kept-secret-value")];
    CollectionEnvironments::open(&ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let journal = journal();
    session(&ws, true, &journal, 1).run("1", "rename_item", &json!({"from": "shop", "to": "store"})).unwrap();
    let id = entry_id(&journal, 1, "1");
    let other = workspace("vault-other");
    assert!(journal.lock().unwrap().apply(id, &other).is_err());
    let token = |collection: &str| CollectionEnvironments::open(&ws, collection).unwrap().load("dev").unwrap().variables[0].value.clone();
    journal.lock().unwrap().apply(id, &ws).unwrap();
    assert_eq!(token("store"), "kept-secret-value");
    assert!(journal.lock().unwrap().undo_turn(1, &ws).skipped.is_empty());
    assert_eq!(token("shop"), "kept-secret-value");
}

#[test]
fn a_staged_request_is_sent_as_staged() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
    let seen = std::thread::spawn(move || {
        let request = server.recv().unwrap();
        let target = request.url().to_string();
        request.respond(tiny_http::Response::from_string("ok")).unwrap();
        target
    });
    let ws = workspace("send");
    ws.write_request(&path("shop/ping"), &doc(&format!("{url}/old"))).unwrap();
    let chat = session(&ws, true, &journal(), 1);
    save(&chat, "1", "shop/ping", &format!("{url}/new"));
    let sent = chat.run("2", "send_request", &json!({"path": "shop/ping"})).unwrap();
    assert_eq!(sent["status"], 200);
    assert_eq!(seen.join().unwrap(), "/new");
    assert!(ws.read_request(&path("shop/ping")).unwrap().url.ends_with("/old"));
}

#[test]
fn the_model_is_told_what_the_user_decided() {
    let mut history = vec![json!({"role": "tool", "tool_call_id": "a", "content": "{\"saved\":true,\"review\":\"staged\"}"})];
    mark_tool_result(&mut history, "a", "discarded by the user");
    let content: Value = serde_json::from_str(history[0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(content, json!({"saved": true, "review": "discarded by the user"}));
}

#[test]
fn staged_folder_settings_apply_to_a_staged_send_and_can_be_undone() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let seen = std::thread::spawn(move || {
        let request = server.recv().unwrap();
        let team = request.headers().iter().find(|h| h.field.equiv("X-Team")).map(|h| h.value.to_string());
        let url = request.url().to_string();
        let _ = request.respond(tiny_http::Response::from_string("ok"));
        (url, team)
    });
    let ws = workspace("folder");
    ws.write_request(&path("shop/users/ping"), &doc("/ping")).unwrap();
    let journal = journal();
    let chat = session(&ws, true, &journal, 1);
    let set = |call: &str, at: &str, settings: Value| chat.run(call, "save_folder_settings", &json!({"path": at, "settings": settings})).unwrap();
    set("1", "shop/users", json!({"headers": [{"key": "X-Team", "value": "a"}]}));
    // The review copy exists by now and knows no `collection.json` of the real folder yet.
    set("2", "shop", json!({"base_url": format!("{base}/v1")}));
    assert_eq!(chat.run("3", "read_folder_settings", &json!({"path": "shop/users"})).unwrap()["inherited"]["base_url"]["from"], "shop");
    assert_eq!(chat.run("4", "send_request", &json!({"path": "shop/users/ping"})).unwrap()["status"], 200);
    assert_eq!(seen.join().unwrap(), ("/v1/ping".to_string(), Some("a".to_string())));
    assert_eq!(ws.read_folder_settings(&path("shop")).unwrap(), Default::default(), "still only staged");

    CollectionEnvironments::open(&ws, "shop").unwrap().save(&Environment { name: "dev".into(), variables: vec![EnvVar::new("key", "pasted-secret-1")], ..Default::default() }).unwrap();
    let headers = json!({"headers": [{"key": "K", "value": "pasted-secret-1"}]});
    let error = chat.run("5", "save_folder_settings", &json!({"path": "shop/users", "settings": headers})).unwrap_err().to_string();
    assert!(error.contains("Refused") && !error.contains("pasted-secret-1"), "{error}");
    // Pasted by the user, read in the review copy, which has no vault.
    ws.create_folder(&path("shop/pasted")).unwrap();
    ws.write_folder_settings(&path("shop/pasted"), &serde_json::from_value(headers).unwrap()).unwrap();
    let read = session(&ws, true, &journal, 2).run("6", "read_folder_settings", &json!({"path": "shop/pasted"})).unwrap();
    assert!(!read.to_string().contains("pasted-secret-1") && read["settings"]["headers"][0]["value"] == "{{key}}", "{read}");

    let id = || std::fs::read_to_string(ws.root().join("shop/collection.json")).unwrap().split("\"id\": \"").nth(1).unwrap()[..32].to_string();
    let before = id();
    let summary = journal.lock().unwrap().find(1, "2").unwrap().summary.clone();
    assert!(summary.details.iter().any(|l| l.kind == DiffKind::Added && l.text.contains("/v1")) && summary.lines[0].label == "Applies to", "{summary:?}");
    for call in ["1", "2"] {
        let entry = entry_id(&journal, 1, call);
        journal.lock().unwrap().apply(entry, &ws).unwrap();
    }
    assert_eq!(ws.read_folder_settings(&path("shop")).unwrap().base_url, format!("{base}/v1"));
    let report = journal.lock().unwrap().undo_turn(1, &ws);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(ws.read_folder_settings(&path("shop")).unwrap(), Default::default());
    assert_eq!(id(), before, "undo keeps the collection attached to its secrets");
}
