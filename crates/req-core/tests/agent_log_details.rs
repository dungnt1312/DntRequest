//! The request log for agents: one row in full, pages, headers without credentials, and requests over time.

mod bulk_common;
mod common;
mod mcp_common;

use common::{Fixture, run, run_error};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Caller;
use req_core::environment_store::{EnvVar, Environment};
use req_core::project_ref::ProjectKey;
use req_core::request_log_record::LogRecord;
use req_core::request_log_store::RequestLog;
use serde_json::{Value, json};
use std::sync::Arc;

const MINUTE: u64 = 60_000;

struct Desk {
    f: Fixture,
    log: Arc<RequestLog>,
}

impl Desk {
    fn new() -> Self {
        let f = Fixture::new();
        let log = Arc::new(RequestLog::open(&f.dir.join("requests.sqlite")).unwrap());
        Self { f, log }
    }

    fn add(&self, at_ms: u64, edit: impl FnOnce(&mut LogRecord)) {
        let pairs = |list: &[(&str, &str)]| list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut record = LogRecord {
            at_ms,
            project: Some(ProjectKey::of(&self.f.ws)),
            caller: "user".into(),
            method: "GET".into(),
            url: format!("http://a.test/{at_ms}"),
            outcome: "ok".into(),
            status: Some(200),
            request_headers: pairs(&[("X-Trace", "7"), ("Authorization", "Bearer typed-by-hand"), ("Cookie", "sid=typed-cookie"), ("Client-Secret", "typed-too")]),
            request_body: Some("asked".into()),
            response_headers: pairs(&[("Content-Type", "text/plain"), ("Set-Cookie", "sid=made-by-server")]),
            response_body: Some("answered".into()),
            ..Default::default()
        };
        edit(&mut record);
        self.log.append(record);
        self.log.flush();
    }

    fn ctx(&self) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..self.f.context(Caller::Mcp) }
    }

    fn rows(&self, args: Value) -> Vec<Value> {
        run(&self.ctx(), "query_request_log", args)["rows"].as_array().unwrap().clone()
    }

    fn all_ids(&self) -> Vec<i64> {
        self.log.query(&Default::default(), 100, 0).unwrap().iter().map(|row| row.id).collect()
    }
}

#[test]
fn one_row_comes_in_full_without_credentials() {
    let desk = Desk::new();
    desk.add(5, |_| {});
    let id = desk.all_ids()[0];
    let rows = desk.rows(json!({"id": id}));
    assert_eq!((rows.len(), &rows[0]["request_body"], &rows[0]["response_body"]), (1, &json!("asked"), &json!("answered")));
    assert_eq!(rows[0]["request_headers"][0], json!({"key": "X-Trace", "value": "7"}));
    assert_eq!(rows[0]["response_headers"][0], json!({"key": "Content-Type", "value": "text/plain"}));
    let text = rows[0].to_string();
    assert!(text.contains("Authorization") && !["typed-by-hand", "typed-cookie", "typed-too", "made-by-server"].iter().any(|value| text.contains(value)), "{text}");
}

#[test]
fn headers_come_only_when_asked_for_and_never_what_hooks_made() {
    let desk = Desk::new();
    desk.add(5, |record| record.hook_count = 1);
    assert!(desk.rows(json!({}))[0].get("request_headers").is_none());
    let row = &desk.rows(json!({"include_headers": true}))[0];
    assert!(row.get("request_body").is_none(), "bodies have a switch of their own");
    assert_eq!(row["request_headers"], Value::Null);
    assert_eq!(row["response_headers"][0]["key"], "Content-Type");
    let row = &desk.rows(json!({"id": desk.all_ids()[0]}))[0];
    assert_eq!((&row["request_headers"], &row["request_body"]), (&Value::Null, &Value::Null));
    assert!(!row.to_string().contains("X-Trace") && !row.to_string().contains("asked"));
}

#[test]
fn a_row_of_another_project_or_of_a_hook_is_like_none() {
    let desk = Desk::new();
    desk.add(1, |record| record.project = Some(ProjectKey::of_dir(&desk.f.dir)));
    desk.add(2, |record| record.project = None);
    desk.add(3, |record| (record.parent_send_id, record.sent_by_hook) = (Some("p".into()), Some("request before".into())));
    let ids = [desk.all_ids(), vec![4711]].concat();
    let errors: Vec<String> = ids.iter().map(|id| run_error(&desk.ctx(), "query_request_log", json!({"id": id}))).collect();
    assert!(errors.len() == 4 && errors.iter().all(|error| *error == errors[0]) && !errors[0].contains("4711"), "{errors:?}");
    assert!(run_error(&desk.ctx(), "query_request_log", json!({"id": "x"})).contains("id"));
}

#[test]
fn pages_follow_each_other() {
    let desk = Desk::new();
    (1..=5).for_each(|at| desk.add(at, |_| {}));
    let page = |offset: u64| desk.rows(json!({"limit": 2, "offset": offset})).iter().map(|row| row["at_ms"].as_u64().unwrap()).collect::<Vec<_>>();
    assert_eq!((page(0), page(2), page(4), page(6)), (vec![5, 4], vec![3, 2], vec![1], vec![]));
    assert!(run_error(&desk.ctx(), "query_request_log", json!({"offset": -1})).contains("offset"));
}

/// Row numbers and offsets are given out by the app; a PIN that is one of them must not make the agent a guesser, and the
/// answer must not tell that it is one.
#[test]
fn a_row_number_that_is_a_pin_is_no_guess() {
    let desk = Desk::new();
    let pin = EnvVar::new("pin", "4711");
    desk.f.environments("shop").save(&Environment { name: "dev".into(), variables: vec![pin], ..Default::default() }).unwrap();
    let session = req_core::chat_write_session::ChatWriteSession::new(ToolContext { caller: Caller::Chat, ..desk.ctx() }, false, Default::default(), 1);
    let error = |id: u64| format!("{:#}", session.run("1", "query_request_log", &json!({"id": id})).unwrap_err());
    assert_eq!(error(4711), error(4712));
    let error = |id: u64| format!("{:#}", session.run("1", "save_response_example", &json!({"path": "shop/x", "label": "x", "from_log": id})).unwrap_err());
    assert_eq!(error(4711), error(4712));
    assert!(session.run("1", "query_request_log", &json!({"offset": 4711})).is_ok());
    // Everything else in the same call is checked as before.
    assert!(session.run("1", "query_request_log", &json!({"offset": 0, "text": "4711"})).is_err());
}

#[test]
fn requests_are_counted_over_time() {
    let desk = Desk::new();
    let start = 1_000 * MINUTE;
    for (at, caller) in [(0, "user"), (1, "mcp"), (1, "mcp"), (12, "user")] {
        desk.add(start + at * MINUTE, |record| record.caller = caller.into());
    }
    desk.add(start, |record| record.project = None);
    let stats = |args: Value| run(&desk.ctx(), "request_stats", args);
    let over_time = &stats(json!({"bucket_minutes": 5}))["over_time"];
    assert_eq!(over_time, &json!([{"at_ms": start, "user": 1, "chat": 0, "mcp": 2, "schedule": 0}, {"at_ms": start + 10 * MINUTE, "user": 1, "chat": 0, "mcp": 0, "schedule": 0}]));
    let whole = stats(json!({"bucket_minutes": 5, "from_ms": start, "to_ms": start + 14 * MINUTE}));
    assert_eq!(whole["over_time"].as_array().unwrap().len(), 3, "with the empty one between");
    assert!(stats(json!({})).get("over_time").is_none());
    for wrong in [json!({"bucket_minutes": 0}), json!({"bucket_minutes": "5"}), json!({"bucket_minutes": 1, "from_ms": 0, "to_ms": start})] {
        assert!(run_error(&desk.ctx(), "request_stats", wrong).contains("bucket_minutes"));
    }
}
