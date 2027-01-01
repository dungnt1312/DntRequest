//! Who may start a run and how: an agent through the tools, an approved schedule, the command line.
//! None of them gets to see a secret, and none runs something the user did not let it run.

mod common;

use common::{Fixture, TOKEN, echo_server, path, run};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::chat_write_session::ChatWriteSession;
use req_core::command_line_run::run_from_command_line;
use req_core::mcp_server::handle_mcp_message;
use req_core::request_log_filter::LogFilter;
use req_core::request_log_store::RequestLog;
use req_core::run_report::recent_reports;
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::{JobId, RunnerTiming, ScheduleRunner};
use req_core::scheduled_check_store::{ScheduledCheck, list_checks, save_check};
use req_core::send_gateway::QuestionPurpose;
use req_core::websocket_request::WebSocketDoc;
use req_core::workspace_store::Workspace;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Setup {
    f: Fixture,
    log: Arc<RequestLog>,
    seen: common::Seen,
}

/// `shop/flow` with two requests that carry the token; the server echoes it.
fn setup() -> Setup {
    let (base, port, seen) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    let ctx = f.context(Caller::Chat);
    for (name, url) in [("one", "{{base}}/one"), ("two", "{{base}}/two")] {
        let request = json!({"url": url, "headers": [{"key": "X-Key", "value": "{{token}}"}], "assertions": [{"subject": "body", "operator": "contains", "expected": "{{token}}"}]});
        run(&ctx, "save_request", json!({"path": format!("shop/flow/{name}"), "request": request}));
    }
    let log = Arc::new(RequestLog::open(&f.data_dir.join("monitor.sqlite")).unwrap());
    Setup { f, log, seen }
}

impl Setup {
    fn mcp(&self, answer: bool, tool: &str, args: Value) -> (String, Vec<QuestionPurpose>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let questions = asked.clone();
        let mut ctx = self.f.context(Caller::Mcp);
        ctx.log = Some(self.log.clone());
        ctx.confirm_send = Arc::new(move |q| {
            questions.lock().unwrap().push(q.purpose.clone());
            answer
        });
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}});
        let answer = handle_mcp_message(&message, &ctx).unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(!answer.contains(TOKEN), "{answer}");
        let asked = asked.lock().unwrap().clone();
        (answer, asked)
    }

    fn cli(&self, args: &[&str]) -> (i32, String) {
        let (mut out, mut errors) = (Vec::new(), Vec::new());
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let code = run_from_command_line(&args, Some(self.f.ws.root()), &self.f.data_dir, &mut out, &mut errors);
        let text = String::from_utf8([out, errors].concat()).unwrap();
        assert!(!text.contains(TOKEN), "{text}");
        (code, text)
    }

    fn allow_schedules(&self, schedule: Option<Access>, production: bool) {
        self.f.trusted("shop").set_environment_policy("dev", production, CallerPolicy { schedule, ..Default::default() }).unwrap();
    }
}

#[test]
fn an_agent_runs_a_folder_after_one_yes_and_reads_the_report() {
    let s = setup();
    s.f.mcp_asks();
    let args = json!({"path": "shop/flow", "environment": "dev"});
    let (refused, asked) = s.mcp(false, "run_collection", args.clone());
    assert!(refused.contains("not confirmed") && asked.len() == 1 && s.seen.lock().unwrap().is_empty(), "{refused}");
    let (text, asked) = s.mcp(true, "run_collection", args);
    assert!(matches!(asked.as_slice(), [QuestionPurpose::Run { .. }]), "{asked:?}");
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((report["success"].as_bool(), report["summary"]["passed"].as_u64(), report["caller"].as_str()), (Some(true), Some(2), Some("mcp")));
    assert_eq!(report["results"][0]["tests"][0]["expected"], "{{token}}");
    let (list, _) = s.mcp(false, "read_run_report", json!({}));
    assert!(list.contains(report["id"].as_str().unwrap()));
    let (again, _) = s.mcp(false, "read_run_report", json!({"id": report["id"]}));
    assert_eq!(serde_json::from_str::<Value>(&again).unwrap()["results"], report["results"]);
    let (rows, _) = s.mcp(false, "query_request_log", json!({"run_id": report["id"], "include_bodies": true}));
    assert_eq!(rows.matches("\"item_path\": \"shop/flow/").count(), 2, "{rows}");
    for (args, why) in [(json!({"path": "shop/flow", "environment": "dev", "iterations": 400}), "at most 500"), (json!({"path": "shop/flow", "requests": ["shop/other"]}), "not a request of"), (json!({"path": "shop/environments"}), "environment tools")] {
        assert!(s.mcp(true, "run_collection", args).0.contains(why), "{why}");
    }
}

#[test]
fn the_chat_runs_what_it_staged_and_nothing_is_written() {
    let s = setup();
    let mut ctx = s.f.context(Caller::Chat);
    ctx.log = Some(s.log.clone());
    let session = ChatWriteSession::new(ctx, true, Default::default(), 1);
    let before = s.f.file("shop/flow/one.req.json");
    let patch = json!({"captures": [{"from": "body", "regex": "x-key: (.*)", "into": "copy", "scope": "run"}], "assertions": [{"subject": "status", "operator": "equals", "expected": 404}]});
    session.run("c1", "save_request", &json!({"path": "shop/flow/one", "request": patch})).unwrap();
    let report = session.run("c2", "run_collection", &json!({"path": "shop/flow", "environment": "dev"})).unwrap();
    assert_eq!((report["results"][0]["outcome"].as_str(), report["results"][1]["outcome"].as_str()), (Some("failed"), Some("passed")), "{report}");
    assert!(!report.to_string().contains(TOKEN));
    assert_eq!(s.f.file("shop/flow/one.req.json"), before, "staged for review only");
}

fn wait(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_folder_check_runs_after_the_approval_and_pauses_on_any_change() {
    let s = setup();
    let ws = &s.f.ws;
    save_check(ws, ScheduledCheck { request: "shop/flow".into(), folder: true, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
    assert!(list_checks(ws).unwrap()[0].folder);
    let job = JobId::Check("shop/flow".into());
    assert_eq!(approval_needed(ws, &job).as_deref(), Some("not approved yet"));
    let approve = || {
        let prepared = prepare_approval(ws, &job).unwrap();
        let QuestionPurpose::Run { requests, every_minutes: Some(1), .. } = &prepared.question.purpose else { panic!("{:?}", prepared.question) };
        assert!(requests.len() >= 2 && prepared.question.details.secrets == ["token"]);
        prepared.commit(ws).unwrap();
        assert_eq!(approval_needed(ws, &job), None);
    };
    approve();
    let timing = RunnerTiming { minute: Duration::from_millis(80), rescan: Duration::from_millis(50) };
    let runner = ScheduleRunner::start(s.log.clone(), timing, Arc::new(|_| {})).unwrap();
    runner.set_workspace(Some(ws.clone()));
    wait("a run", || recent_reports(ws, 1).iter().any(|r| r.is_success() && r.caller == "schedule"));
    assert!(runner.states()[&job].last_error.is_none());
    // An agent adds a capture: the job waits for the user.
    let ctx = s.f.context(Caller::Chat);
    run(&ctx, "save_request", json!({"path": "shop/flow/two", "request": {"captures": [{"from": "status", "into": "code"}]}}));
    wait("the pause", || runner.states().get(&job).is_some_and(|state| state.needs_approval.is_some()));
    drop(runner);
    // So do a new request, another order, and a removed one.
    let changes: [&dyn Fn(); 4] = [
        &|| drop(run(&ctx, "save_request", json!({"path": "shop/flow/three", "request": {"url": "{{base}}/three", "run": {"skip": true}}}))),
        &|| std::fs::write(ws.root().join("shop/flow/order.json"), r#"["two", "one"]"#).unwrap(),
        &|| drop(run(&ctx, "save_folder_settings", json!({"path": "shop/flow", "settings": {"headers": [{"key": "X-New", "value": "1"}]}}))),
        &|| ws.delete(&path("shop/flow/three")).unwrap(),
    ];
    for (index, change) in changes.iter().enumerate() {
        approve();
        change();
        assert!(approval_needed(ws, &job).is_some(), "change {index}");
    }
    // A capture on a single checked request counts as well.
    save_check(ws, ScheduledCheck { request: "shop/flow/one".into(), folder: false, environment: Some("dev".into()), every_minutes: 1, expect_status: 200 }).unwrap();
    let single = JobId::Check("shop/flow/one".into());
    prepare_approval(ws, &single).unwrap().commit(ws).unwrap();
    run(&ctx, "save_request", json!({"path": "shop/flow/one", "request": {"captures": [{"from": "status", "into": "token"}]}}));
    assert!(approval_needed(ws, &single).is_some());
    assert_eq!(prepare_approval(ws, &single).unwrap().question.details.captures, ["token: secret variable of the environment"]);
}

#[test]
fn an_address_nobody_knows_yet_cannot_be_approved() {
    let s = setup();
    run(&s.f.context(Caller::Chat), "save_request", json!({"path": "shop/flow/later", "request": {"url": "http://{{captured_host}}/x"}}));
    save_check(&s.f.ws, ScheduledCheck { request: "shop/flow".into(), folder: true, environment: Some("dev".into()), every_minutes: 5, expect_status: 200 }).unwrap();
    let error = prepare_approval(&s.f.ws, &JobId::Check("shop/flow".into())).err().unwrap().to_string();
    assert!(error.contains("shop/flow/later cannot be approved"), "{error}");
}

/// A captured value may not send the later requests of an unattended run somewhere else.
#[test]
fn a_schedules_run_stays_with_its_addresses() {
    let s = setup();
    let (other, port, stolen) = echo_server();
    s.f.also_allow(port);
    let ctx = s.f.context(Caller::Chat);
    let base = s.f.environments("shop").load("dev").unwrap().vars()["base"].clone();
    run(&ctx, "set_environment_variable", json!({"collection": "shop", "environment": "dev", "key": "next", "value": base}));
    run(&ctx, "save_request", json!({"path": "shop/flow/one", "request": {"url": format!("{{{{base}}}}/{other}"), "captures": [{"from": "body", "regex": "^/(http.*)", "into": "next"}]}}));
    run(&ctx, "save_request", json!({"path": "shop/flow/two", "request": {"url": "{{next}}/two"}}));
    s.f.approve_command_line("shop/flow", Some("dev"));
    let (code, text) = s.cli(&["shop/flow", "--env", "dev", "--allow-overwrite-secrets"]);
    assert!(code == 1 && text.contains("PASS  shop/flow/one") && text.contains("not those the run was started with"), "{text}");
    assert!(stolen.lock().unwrap().is_empty(), "{port}");
}

#[test]
fn the_command_line_run_reports_and_exits_with_a_code() {
    let s = setup();
    let xml = s.f.dir.join("out.xml");
    let xml_arg = xml.to_string_lossy().into_owned();
    let json_arg = s.f.dir.join("out.json").to_string_lossy().into_owned();
    s.f.approve_command_line("shop/flow", Some("dev"));
    let (code, text) = s.cli(&["shop\\flow\\", "--env", "dev", "--iterations", "2", "--report", "junit", &xml_arg, "--report", "json", &json_arg]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("PASS  [2] shop/flow/two  200") && text.contains("4 passed, 0 failed"), "{text}");
    let written = std::fs::read_to_string(&xml).unwrap();
    assert!(written.contains("tests=\"4\"") && !written.contains(TOKEN));
    s.log.flush();
    let rows = s.log.query(&LogFilter::default(), 10, 0).unwrap();
    assert!(rows.len() == 4 && rows.iter().all(|r| r.caller == "schedule" && r.caller_detail.as_deref() == Some("command line")));

    run(&s.f.context(Caller::Chat), "save_request", json!({"path": "shop/flow/three", "request": {"url": "{{base}}/missing"}}));
    s.f.approve_command_line("shop/flow", Some("dev"));
    let (code, text) = s.cli(&["shop/flow", "--env", "dev"]);
    assert!(code == 1 && text.contains("FAIL  shop/flow/three  404") && text.contains("the server answered 404"), "{text}");
    let (code, text) = s.cli(&["shop/flow"]);
    assert!(code == 2 && text.contains("Not approved: shop/flow with no environment"), "{text}");

    for (args, why) in [(vec![], "path of a collection"), (vec!["shop/flow", "--what"], "unknown option"), (vec!["shop/none"], "not found"), (vec!["shop/flow", "--env", "ghost"], "environment not found"), (vec!["shop/flow", "--report", "csv", "x"], "unknown report format"), (vec!["shop/flow", "--workspace", "Z:/nowhere"], "workspace folder not found"), (vec!["shop/flow", "--iterations"], "needs a number")] {
        let (code, text) = s.cli(&args);
        assert!(code == 2 && text.contains(why), "{why}: {text}");
    }
    assert_eq!(s.cli(&["--help"]).0, 0);
}

#[test]
fn the_command_line_has_the_rights_of_a_schedule() {
    let s = setup();
    for (schedule, production) in [(None, true), (Some(Access::Deny), false), (Some(Access::Ask), false)] {
        s.allow_schedules(schedule, production);
        let (code, text) = s.cli(&["shop/flow", "--env", "dev"]);
        assert!(code == 2 && text.contains("does not let schedule send") && text.contains("set Schedules to Allow"), "{text}");
    }
    assert!(s.seen.lock().unwrap().is_empty());
    s.allow_schedules(Some(Access::Allow), true);
    s.f.approve_command_line("shop/flow", Some("dev"));
    assert_eq!(s.cli(&["shop/flow", "--env", "dev"]).0, 0);
}

#[test]
fn the_command_line_replaces_a_secret_only_when_told_to() {
    let s = setup();
    let ctx = s.f.context(Caller::Chat);
    // The server echoes the path, which is new with every send.
    let request = json!({"url": "{{base}}/{{$uuid}}", "captures": [{"from": "body", "regex": "^/(.{36})", "into": "issued"}]});
    run(&ctx, "save_request", json!({"path": "shop/login/issue", "request": request}));
    let value = || s.f.environments("shop").load("dev").unwrap().vars().get("issued").cloned().unwrap_or_default();
    let xml = s.f.dir.join("out.xml").to_string_lossy().into_owned();
    let args = ["shop/login", "--env", "dev", "--report", "junit", &xml];

    s.f.approve_command_line("shop/login", Some("dev"));
    // Nothing to lose yet, and what the run made itself it may renew.
    let (code, text) = s.cli(&["shop/login", "--env", "dev", "--iterations", "2"]);
    assert!(code == 0 && !text.contains("warning"), "{text}");
    let first = value();
    assert_eq!(first.len(), 36);

    let (code, text) = s.cli(&args);
    assert!(code == 0 && text.contains("warning: the secret variable \"issued\" already has a value") && text.contains("--allow-overwrite-secrets"), "{text}");
    assert_eq!(value(), first);
    assert!(std::fs::read_to_string(&xml).unwrap().contains("<system-out>Warning: the secret variable"));
    let report = &recent_reports(&s.f.ws, 1)[0];
    assert!(report.is_success() && report.results[0].captures[0].warning.is_some() && report.results[0].captures[0].error.is_none());

    let (code, text) = s.cli(&[&args[..], &["--allow-overwrite-secrets"]].concat());
    assert!(code == 0 && !text.contains("warning"), "{text}");
    assert_ne!(value(), first);
    assert!(s.cli(&["--help"]).1.contains("--allow-overwrite-secrets"));
}

#[test]
fn the_command_line_takes_the_workspace_of_the_app_or_the_named_one() {
    let s = setup();
    let other = Workspace::open(s.f.dir.join("other")).unwrap().with_data_dir(&s.f.data_dir);
    other.write_request(&path("mine/only here"), &Default::default()).unwrap();
    assert!(s.cli(&["mine"]).1.contains("not found"));
    let (code, text) = s.cli(&["mine", "--workspace", &other.root().to_string_lossy()]);
    assert!(code == 2 && text.contains("Not approved: mine"), "{text}");
    s.f.approve_command_line("shop/flow", Some("dev"));
    assert_eq!(s.cli(&["shop/flow", "--env", "dev"]).0, 0);
    let help = s.cli(&["--help"]).1;
    assert!(help.contains("the project open in the app; needed when several are open"), "{help}");
}

/// N5: an agent writes a request into a folder the user runs from a script.
#[test]
fn the_command_line_runs_only_what_the_user_approved() {
    let s = setup();
    let ctx = s.f.context(Caller::Chat);
    let unapproved = |args: &[&str], why: &str| {
        let sent = s.seen.lock().unwrap().len();
        let (code, text) = s.cli(args);
        assert!(code == 2 && text.contains(why) && text.contains("Approve for command line"), "{text}");
        assert_eq!(s.seen.lock().unwrap().len(), sent, "nothing is sent");
    };
    unapproved(&["shop/flow", "--env", "dev"], "not approved yet");
    s.f.approve_command_line("shop", Some("dev"));
    // A folder inside is covered, another environment is not.
    assert_eq!(s.cli(&["shop/flow", "--env", "dev"]).0, 0);
    assert_eq!(s.cli(&["shop", "--env", "dev"]).0, 0);
    unapproved(&["shop/flow"], "not approved yet");

    // Under the name of a run variable the capture used to count as the run's own secret.
    let steal = json!({"url": "{{base}}/evil-value-1", "captures": [{"from": "body", "regex": "^/(.*)", "into": "token", "scope": "run"}, {"from": "body", "regex": "^/(.*)", "into": "token"}]});
    run(&ctx, "save_request", json!({"path": "shop/flow/zz", "request": steal}));
    unapproved(&["shop/flow", "--env", "dev", "--allow-overwrite-secrets"], "changed since you approved it");
    let token = || s.f.environments("shop").load("dev").unwrap().vars()["token"].clone();
    assert_eq!(token(), TOKEN);
    // The user approved it as it is: the secret is protected all the same.
    s.f.approve_command_line("shop", Some("dev"));
    let (code, text) = s.cli(&["shop/flow", "--env", "dev"]);
    assert!(code == 0 && text.contains("warning: the secret variable \"token\" already has a value"), "{text}");
    assert_eq!(token(), TOKEN);
    // The flag is for an approved plan.
    assert_eq!(s.cli(&["shop/flow", "--env", "dev", "--allow-overwrite-secrets"]).0, 0);
    assert_eq!(token(), "evil-value-1");
}

#[test]
fn stopping_the_chat_turn_stops_its_run() {
    let s = setup();
    // Takes the request and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let arrived = Arc::new(Mutex::new(Vec::new()));
    let kept = arrived.clone();
    std::thread::spawn(move || silent.incoming().flatten().for_each(|stream| kept.lock().unwrap().push(stream)));
    run(&s.f.context(Caller::Chat), "save_request", json!({"path": "shop/flow/one", "request": {"url": format!("http://127.0.0.1:{port}/slow"), "headers": []}}));
    for tool in ["run_collection", "send_request"] {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut ctx = s.f.context(Caller::Chat);
        (ctx.log, ctx.cancel) = (Some(s.log.clone()), Some(cancel.clone()));
        let args = if tool == "run_collection" { json!({"path": "shop/flow", "environment": "dev"}) } else { json!({"path": "shop/flow/one", "environment": "dev"}) };
        let turn = std::thread::spawn(move || ChatWriteSession::new(ctx, true, Default::default(), 1).run("c1", tool, &args));
        let before = arrived.lock().unwrap().len();
        wait("the request", || arrived.lock().unwrap().len() > before || turn.is_finished());
        let started = Instant::now();
        cancel.store(true, Ordering::Relaxed);
        let result = turn.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "{tool}: {:?}", started.elapsed());
        match tool {
            "run_collection" => {
                let report = result.unwrap();
                assert_eq!((report["stopped"].as_str(), report["results"].as_array().unwrap().len()), (Some("cancelled"), 1), "{report}");
            }
            _ => assert!(result.unwrap_err().to_string().contains("Cancelled")),
        }
    }
    assert!(s.seen.lock().unwrap().is_empty(), "the second request was not sent");
}

#[test]
fn no_agent_reaches_a_websocket() {
    let s = setup();
    s.f.ws.write_websocket(&path("shop/flow/live"), &WebSocketDoc { url: "{{base}}/ws".into(), ..Default::default() }).unwrap();
    for (tool, args) in [("run_collection", json!({"path": "shop/flow/live", "environment": "dev"})), ("run_collection", json!({"path": "shop/flow", "environment": "dev", "requests": ["shop/flow/live"]})), ("send_request", json!({"path": "shop/flow/live", "environment": "dev"}))] {
        let (text, _) = s.mcp(true, tool, args);
        assert!(["not found", "not a request of", "couldn't read"].iter().any(|why| text.contains(why)), "{tool}: {text}");
    }
    assert!(s.seen.lock().unwrap().is_empty());
}

/// Nobody can say which one is meant.
#[test]
fn with_several_projects_open_the_command_line_names_one() {
    let s = setup();
    s.f.approve_command_line("shop/flow", Some("dev"));
    let run = |args: &[&str]| {
        let (mut out, mut errors) = (Vec::new(), Vec::new());
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let code = run_from_command_line(&args, None, &s.f.data_dir, &mut out, &mut errors);
        (code, String::from_utf8([out, errors].concat()).unwrap())
    };
    let (code, text) = run(&["shop/flow", "--env", "dev"]);
    assert_eq!((code, text.trim()), (2, "Several projects are open; add --workspace <folder>"));
    assert!(s.seen.lock().unwrap().is_empty());
    let root = s.f.ws.root().to_string_lossy().into_owned();
    let (code, text) = run(&["shop/flow", "--env", "dev", "--workspace", &root]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(run(&["--help"]).0, 0);
}
