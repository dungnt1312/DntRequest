//! Two projects with equal names inside share one log file, and none of what the other one did.

mod common;

use common::{Fixture, path, run};
use req_core::agent_activity_log::ActivityFilter;
use req_core::api_tool_registry::ToolContext;
use req_core::app_paths::now_ms;
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::dashboard_panel_extract::ExtractRule;
use req_core::dashboard_panel_store::{Panel, PanelRef, save_panel};
use req_core::project_ref::ProjectKey;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_record::LogRecord;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::response_value_rule::ValueRule;
use req_core::response_value_series::{latest_stored_answer, panel_series, panel_series_of_user};
use req_core::send_gateway::{SendContext, send_saved};
use req_core::value_panel_approvals::save_panel_of_user;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

struct Projects {
    log: Arc<RequestLog>,
    file: PathBuf,
    one: Fixture,
    two: Fixture,
}

/// `shop/orders` of a project answers with its number `n`.
fn project(n: u32) -> Fixture {
    let f = Fixture::new();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let _ = request.respond(tiny_http::Response::from_string(json!({"n": n}).to_string()));
        }
    });
    f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    f
}

fn key(f: &Fixture) -> ProjectKey {
    ProjectKey::of(&f.ws)
}

impl Projects {
    fn new() -> Self {
        let (one, two) = (project(1), project(2));
        let file = one.dir.join("monitor.sqlite");
        Self { log: Arc::new(RequestLog::open(&file).unwrap()), file, one, two }
    }

    fn send(&self, f: &Fixture) {
        let mut context = SendContext::new(f.ws.clone(), Arc::new(|_| true));
        context.log = Some(self.log.clone());
        let orders = path("shop/orders");
        send_saved(&context, &orders, &f.ws.read_request(&orders).unwrap(), Some("dev"), Caller::User);
        self.log.flush();
    }

    fn agent(&self, f: &Fixture) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..f.context(Caller::Mcp) }
    }

    /// As a version before this one wrote it.
    fn old_row(&self) {
        self.log.append(LogRecord { at_ms: 1, caller: "user".into(), collection: Some("shop".into()), item_path: Some("shop/orders".into()), method: "GET".into(), url: "https://old.test/orders".into(), status: Some(200), outcome: "ok".into(), response_body: Some(json!({"n": 7}).to_string()), ..Default::default() });
        self.log.flush();
    }

    fn bodies(&self, filter: &LogFilter) -> Vec<String> {
        let rows = self.log.query(filter, 10, 0).unwrap();
        rows.iter().map(|row| self.log.detail(row.id).unwrap().unwrap().response_body.unwrap()).collect()
    }

    fn sql(&self, text: &str) {
        Connection::open(&self.file).unwrap().execute_batch(text).unwrap();
    }
}

#[test]
fn equal_paths_in_two_projects_have_their_own_history() {
    let p = Projects::new();
    p.old_row();
    p.send(&p.one);
    p.send(&p.two);
    let history = |f: &Fixture| LogFilter { item_path: Some("shop/orders".into()), ..LogFilter::of_user(key(f)) };
    // The user sees the row of unknown project under both.
    assert_eq!(p.bodies(&history(&p.one)), [r#"{"n":1}"#, r#"{"n":7}"#]);
    assert_eq!(p.bodies(&history(&p.two)), [r#"{"n":2}"#, r#"{"n":7}"#]);
    assert_eq!(p.log.count(&LogFilter::default()).unwrap(), 3);
    let rows = p.log.query(&history(&p.two), 10, 0).unwrap();
    assert_eq!(rows.iter().map(|row| row.project.clone()).collect::<Vec<_>>(), [Some(key(&p.two)), None]);
    // The preview of a panel takes an old answer only when the project has none.
    let latest = |f: &Fixture| latest_stored_answer(&p.log, &key(f), "shop/orders", None).unwrap().unwrap().body;
    assert_eq!((latest(&p.one), latest(&p.two)), (r#"{"n":1}"#.to_string(), r#"{"n":2}"#.to_string()));
}

#[test]
fn an_agent_sees_only_its_project() {
    let p = Projects::new();
    p.old_row();
    p.send(&p.one);
    p.send(&p.two);
    let agent = p.agent(&p.one);
    // No argument widens it.
    let other = key(&p.two);
    for args in [json!({}), json!({"project": other.as_str()}), json!({"project": null, "with_unassigned": true}), json!({"item_path": "shop/orders", "from_ms": 0})] {
        let mut asked = args.clone();
        asked["include_bodies"] = json!(true);
        let found = run(&agent, "query_request_log", asked);
        let bodies: Vec<&Value> = found["rows"].as_array().unwrap().iter().map(|row| &row["response_body"]).collect();
        assert_eq!(bodies, [&json!(r#"{"n":1}"#)], "{args}");
        assert!(found["rows"][0].get("project").is_none(), "a path of the user's computer is not for an agent");
        assert_eq!(run(&agent, "request_stats", args)["kpis"]["requests"], 1);
    }
    let mut chat = p.agent(&p.two);
    chat.caller = Caller::Chat;
    // Also a chat whose changes wait for review and that works on a copy of the files.
    let session = ChatWriteSession::new(chat, true, SharedJournal::default(), 1);
    session.run("1", "save_request", &json!({"path": "shop/new", "request": {"url": "{{base}}/new"}})).unwrap();
    let found = session.run("2", "query_request_log", &json!({"include_bodies": true})).unwrap();
    assert_eq!((found["rows"].as_array().unwrap().len(), &found["rows"][0]["response_body"]), (1, &json!(r#"{"n":2}"#)));
    // What agents did is kept per project as well.
    p.log.flush();
    let calls = |f: &Fixture| p.log.count_agent_activity(&ActivityFilter { project: Some(key(f)), ..Default::default() }).unwrap();
    assert_eq!((calls(&p.one), calls(&p.two)), (0, 2));
}

fn refresh_panel(f: &Fixture) -> PanelRef {
    let id = PanelRef::new("shop", "orders").unwrap();
    let panel = Panel { title: "Orders".into(), request: "shop/orders".into(), rule: ExtractRule { value: Some("$.n".into()), ..Default::default() }, ..Default::default() };
    save_panel(&f.ws, &id, &panel).unwrap();
    id
}

fn value_panel(f: &Fixture) -> (PanelRef, Panel) {
    let id = PanelRef::new("shop", "number").unwrap();
    let panel = Panel { title: "Number".into(), request: "shop/orders".into(), response_value: Some(ValueRule { path: "$.n".into(), ..Default::default() }), ..Default::default() };
    save_panel_of_user(&f.ws, &id, &panel).unwrap();
    (id, panel)
}

fn numbers(p: &Projects, f: &Fixture, (id, panel): &(PanelRef, Panel)) -> Vec<f64> {
    panel_series(&f.ws, &p.log, id, panel, (0, u64::MAX), 1).unwrap().points.iter().map(|point| point.y).collect()
}

fn points_for_agent(p: &Projects, f: &Fixture) -> Vec<f64> {
    let data = run(&p.agent(f), "read_panel_data", json!({"collection": "shop", "name": "orders"}));
    data["points"].as_array().unwrap().iter().map(|point| point["y"].as_f64().unwrap()).collect()
}

#[test]
fn equal_panels_have_their_own_charts() {
    let p = Projects::new();
    let id = refresh_panel(&p.one);
    refresh_panel(&p.two);
    p.log.add_samples(&key(&p.one), &id.key(), &[(1, "".into(), 10.)]).unwrap();
    p.log.add_samples(&key(&p.two), &id.key(), &[(1, "".into(), 20.), (2, "".into(), 21.)]).unwrap();
    assert_eq!((points_for_agent(&p, &p.one), points_for_agent(&p, &p.two)), (vec![10.], vec![20., 21.]));
    assert_eq!(p.log.latest_samples(&key(&p.one), &id.key()).unwrap(), [(1, String::new(), 10.)]);

    // One panel collects from the start, the other reads what is stored: neither takes the other's or the old answer.
    p.old_row();
    let first = value_panel(&p.one);
    p.send(&p.one);
    p.send(&p.two);
    let second = value_panel(&p.two);
    assert_eq!((numbers(&p, &p.one, &first), numbers(&p, &p.two, &second)), (vec![1.], vec![2.]));
}

#[test]
fn an_old_chart_goes_on_in_the_first_project_that_asks() {
    let p = Projects::new();
    let id = refresh_panel(&p.one);
    refresh_panel(&p.two);
    p.sql("INSERT INTO metric_sample (panel, at_ms, x, y) VALUES ('shop/orders', 1, '', 5.0);");
    // An agent asking does not make them its project's.
    assert!(points_for_agent(&p, &p.two).is_empty());
    p.log.take_over_old_samples(&key(&p.one), &id.key()).unwrap();
    p.log.take_over_old_samples(&key(&p.two), &id.key()).unwrap();
    p.log.add_samples(&key(&p.one), &id.key(), &[(2, "".into(), 6.)]).unwrap();
    assert_eq!((points_for_agent(&p, &p.one), points_for_agent(&p, &p.two)), (vec![5., 6.], vec![]));
}

/// R4-2: nobody knows whose they are. The user may see them in both projects, like the rows they come from.
#[test]
fn old_readings_are_for_the_user_and_never_for_an_agent() {
    let p = Projects::new();
    p.old_row();
    // Within the time an agent may ask about.
    p.sql(&format!("UPDATE request_log SET at_ms = {};", now_ms() - 1000));
    p.sql("INSERT INTO value_metric (id, request, environment, source, path, backfilled) VALUES (40, 'shop/orders', '', 'body', '$.n', 1);
           INSERT INTO value_reading (metric, log_id, at_ms, y) SELECT 40, id, at_ms, 7.0 FROM request_log;");
    let (first, second) = (value_panel(&p.one), value_panel(&p.two));
    let for_agent = |f: &Fixture| {
        let data = run(&p.agent(f), "read_panel_data", json!({"collection": "shop", "name": "number"}));
        assert!(data["points"].as_array().unwrap().iter().all(|point| point["y"] != 7.0), "{data}");
        data["responses"].clone()
    };
    // Before the user looked at either, after a send, and after the user looked.
    assert_eq!((for_agent(&p.two), for_agent(&p.one)), (json!(0), json!(0)));
    p.send(&p.one);
    assert_eq!(for_agent(&p.one), 1);
    let of_user = |f: &Fixture, (id, panel): &(PanelRef, Panel)| -> Vec<f64> { panel_series_of_user(&f.ws, &p.log, id, panel, (0, u64::MAX), 1).unwrap().points.iter().map(|point| point.y).collect() };
    assert_eq!((of_user(&p.one, &first), of_user(&p.two, &second)), (vec![7., 1.], vec![7.]));
    p.send(&p.two);
    assert_eq!((for_agent(&p.one), for_agent(&p.two)), (json!(1), json!(1)));
    assert_eq!((numbers(&p, &p.one, &first), numbers(&p, &p.two, &second)), (vec![1.], vec![2.]));
    assert_eq!((of_user(&p.one, &first), of_user(&p.two, &second)), (vec![7., 1.], vec![7., 2.]));
}
