//! A value panel an agent wrote takes numbers from the user's own answers, so it waits for the user's yes.
//! Real server, real gateway, real vault and log file.

mod common;

use common::{Fixture, contains, path, run};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::app_paths::now_ms;
use req_core::approvals_inbox::{PendingItem, PendingKind, confirm_shown_value_panel, dismiss, pending_approvals};
use req_core::caller_policy::{Access, Caller, CallerPolicy};
use req_core::dashboard_panel_store::{PanelRef, delete_panel, load_panel, rename_panel, save_panel};
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::response_value_series::panel_series;
use req_core::capture_approvals::save_folder_settings;
use req_core::folder_settings::FolderSettings;
use req_core::request_model::KeyValue;
use req_core::value_panel_approvals::{KeptPanels, panel_waits, save_panel_of_user};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::sync::Arc;

struct Setup {
    f: Fixture,
    log: Arc<RequestLog>,
}

impl Setup {
    fn new() -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || server.incoming_requests().for_each(|request| drop(request.respond(tiny_http::Response::from_string(r#"{"total": 7, "other": 8}"#)))));
        let f = Fixture::new();
        f.shop_dev(&format!("http://127.0.0.1:{port}"), port);
        f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { mcp: Some(Access::Allow), ..Default::default() }).unwrap();
        for name in ["shop/stats", "shop/more"] {
            f.ws.write_request(&path(name), &RequestDoc { url: "{{base}}/stats".into(), ..Default::default() }).unwrap();
        }
        let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
        Self { f, log }
    }

    fn agent(&self) -> ToolContext {
        ToolContext { log: Some(self.log.clone()), ..self.f.context(Caller::Mcp) }
    }

    fn agent_saves(&self, change: Value) -> Value {
        let mut args = json!({"collection": "shop", "name": "orders", "request": "shop/stats", "response_value": {"path": "$.total"}});
        change.as_object().unwrap().iter().for_each(|(key, value)| args[key] = value.clone());
        run(&self.agent(), "save_dashboard_panel", args)
    }

    fn user_sends(&self) {
        let mut context = SendContext::new(self.f.ws.clone(), Arc::new(|_| true));
        context.log = Some(self.log.clone());
        let doc = self.f.ws.read_request(&path("shop/stats")).unwrap();
        assert!(matches!(send_saved(&context, &path("shop/stats"), &doc, Some("dev"), Caller::User), SendOutcome::Sent { .. }));
    }

    /// Numbers in the file, whichever panel they are for.
    fn collected(&self) -> i64 {
        self.log.flush();
        Connection::open(self.f.dir.join("log.sqlite")).unwrap().query_row("SELECT COUNT(*) FROM value_reading", [], |row| row.get(0)).unwrap()
    }
}

#[test]
fn a_panel_of_an_agent_collects_nothing_before_the_users_yes() {
    let s = Setup::new();
    s.user_sends();
    let saved = s.agent_saves(json!({}));
    assert_eq!(saved["needs_confirmation"], true, "{saved}");
    s.user_sends();
    // Looking at it does not read the stored answers either.
    let data = run(&s.agent(), "read_panel_data", json!({"collection": "shop", "name": "orders"}));
    assert_eq!((data["points"].as_array().unwrap().len(), data["waiting_for_confirmation"].as_bool()), (0, Some(true)), "{data}");
    assert_eq!(s.collected(), 0);
}

impl Setup {
    fn id(&self, name: &str) -> PanelRef {
        PanelRef::new("shop", name).unwrap()
    }

    fn waits(&self, name: &str) -> bool {
        panel_waits(&self.f.ws, &self.id(name), &load_panel(&self.f.ws, &self.id(name)).unwrap()).unwrap()
    }

    fn inbox(&self) -> Vec<PendingItem> {
        let inbox = pending_approvals(&self.f.ws);
        assert_eq!(inbox.problems, Vec::<String>::new());
        inbox.items
    }

    fn confirm_first(&self) {
        let PendingKind::ValuePanel(shown) = self.inbox().remove(0).kind else { panic!("no value panel is listed") };
        confirm_shown_value_panel(&self.f.ws, &shown).unwrap();
    }

    fn numbers(&self, name: &str) -> Vec<f64> {
        self.log.flush();
        let panel = load_panel(&self.f.ws, &self.id(name)).unwrap();
        panel_series(&self.f.ws, &self.log, &self.id(name), &panel, (0, now_ms() + 1), 1).unwrap().points.iter().map(|p| p.y).collect()
    }
}

#[test]
fn the_inbox_shows_what_is_collected_and_a_yes_starts_it() {
    let s = Setup::new();
    s.agent_saves(json!({"environment": "dev"}));
    let item = s.inbox().remove(0);
    assert_eq!((item.what.as_str(), item.place.as_str()), ("Value panel orders", "shop/stats · environment dev"));
    assert!(item.why.contains("$.total") && item.kind.needs_decision() && !item.can_be_dismissed(), "{item:?}");
    assert_eq!(pending_approvals(&s.f.ws).decisions(), 1, "the badge counts it");
    assert!(dismiss(&s.f.ws, &item).is_err());
    s.confirm_first();
    assert_eq!(s.inbox(), []);
    s.user_sends();
    assert_eq!((s.numbers("orders"), s.collected()), (vec![7.], 1));
}

#[test]
fn a_later_change_of_an_agent_waits_again() {
    for change in [json!({"response_value": {"path": "$.other"}}), json!({"response_value": {"path": "x-count", "source": "header"}}), json!({"request": "shop/more"}), json!({"environment": "dev"})] {
        let s = Setup::new();
        s.agent_saves(json!({}));
        s.confirm_first();
        s.user_sends();
        assert_eq!(s.collected(), 1);
        // How it is drawn is no other number.
        s.agent_saves(json!({"title": "Orders", "response_value": {"path": "$.total", "unit": "pcs", "aggregate": "max", "bucket_minutes": 5}}));
        assert!(!s.waits("orders"));
        s.agent_saves(change.clone());
        assert!(s.waits("orders"), "{change}");
        s.user_sends();
        assert_eq!((s.collected(), s.inbox().len()), (1, 1), "{change}");
        // Back to what the user confirmed: that yes still stands.
        s.agent_saves(json!({}));
        assert!(!s.waits("orders"));
    }
}

#[test]
fn a_yes_counts_for_what_was_shown_only() {
    let s = Setup::new();
    s.agent_saves(json!({}));
    let PendingKind::ValuePanel(shown) = s.inbox().remove(0).kind else { panic!() };
    s.agent_saves(json!({"response_value": {"path": "$.other"}}));
    let error = confirm_shown_value_panel(&s.f.ws, &shown).unwrap_err().to_string();
    assert!(error.contains("not what was shown"), "{error}");
    assert!(s.waits("orders"));
}

#[test]
fn panels_of_the_user_need_no_yes_and_the_yes_follows_the_name() {
    let s = Setup::new();
    s.agent_saves(json!({}));
    let panel = load_panel(&s.f.ws, &s.id("orders")).unwrap();
    save_panel_of_user(&s.f.ws, &s.id("mine"), &panel).unwrap();
    assert!(!s.waits("mine") && s.waits("orders"), "the same number under another name is another panel");
    s.user_sends();
    assert_eq!(s.numbers("mine"), [7.]);
    assert_eq!(s.numbers("orders"), Vec::<f64>::new(), "what another panel has collected is not shown in one that waits");
    let renamed = rename_panel(&s.f.ws, &s.id("mine"), "Renamed").unwrap();
    assert!(!s.waits("renamed"));
    // Removed by the user, then put back by somebody else.
    delete_panel(&s.f.ws, &renamed).unwrap();
    save_panel(&s.f.ws, &renamed, &panel).unwrap();
    assert!(s.waits("Renamed"));
}

/// Files from before this rule, and files that claim to be confirmed.
#[test]
fn a_panel_nobody_can_answer_for_waits() {
    let s = Setup::new();
    let folder = s.f.ws.root().join("shop/dashboards");
    std::fs::create_dir_all(&folder).unwrap();
    let text = json!({"title": "Old", "request": "shop/stats", "chart": "line", "response_value": {"path": "$.total"}, "confirmed": true, "value_panels_confirmed_by_user": {"old": "x"}});
    std::fs::write(folder.join("old.panel.json"), text.to_string()).unwrap();
    s.user_sends();
    assert!(s.waits("old") && s.collected() == 0 && s.inbox().len() == 1);
}

#[test]
fn no_tool_confirms_a_value_panel() {
    let definitions = default_registry().definitions().to_string();
    for word in ["confirm_value", "value_panels_confirmed", "confirmed_by_user"] {
        assert!(!definitions.contains(word), "a tool mentions {word}");
    }
    let s = Setup::new();
    s.agent_saves(json!({}));
    for name in default_registry().names() {
        let args = json!({"path": "shop/nothing", "collection": "shop", "name": "orders", "request": "shop/stats", "response_value": {"path": "$.total"}, "environment": "nothing", "confirm": true, "confirmed": true, "value_panels_confirmed_by_user": {"orders": "x"}});
        let _ = default_registry().run(&s.agent(), name, &args);
    }
    assert!(s.waits("orders"));
    let vaults = std::fs::read_dir(s.f.data_dir.join("vault")).unwrap().flatten().filter(|e| e.path().is_file());
    assert!(cfg!(not(windows)) || vaults.into_iter().all(|e| !contains(&std::fs::read(e.path()).unwrap(), "value_panels")), "encrypted");
}

/// The yes was to numbers from this address, so it does not cover the answers of another one.
#[test]
fn an_agent_changing_the_request_makes_the_panel_wait_again() {
    let sent = [
        ("save_request", json!({"path": "shop/stats", "request": {"url": "{{base}}/other"}})),
        ("save_request", json!({"path": "shop/stats", "request": {"method": "POST"}})),
        ("save_request", json!({"path": "shop/stats", "request": {"headers": [{"key": "X-Team", "value": "b"}]}})),
        ("save_folder_settings", json!({"path": "shop", "settings": {"headers": [{"key": "X-Team", "value": "b"}]}})),
    ];
    for (tool, change) in sent {
        let s = Setup::new();
        s.agent_saves(json!({}));
        s.confirm_first();
        s.user_sends();
        assert_eq!(s.collected(), 1);
        // Nothing of what is sent.
        run(&s.agent(), "save_request", json!({"path": "shop/stats", "request": {"docs": "Totals", "assertions": [{"subject": "status", "expected": "200"}]}}));
        assert!(!s.waits("orders"));
        let before = s.f.ws.read_request(&path("shop/stats")).unwrap();
        run(&s.agent(), tool, change.clone());
        s.user_sends();
        assert_eq!((s.collected(), s.waits("orders"), s.inbox().len()), (1, true, 1), "{tool} {change}");
        if tool == "save_request" {
            // Back to what the user confirmed: that yes still stands.
            s.f.ws.write_request(&path("shop/stats"), &before).unwrap();
            assert!(!s.waits("orders"));
        }
    }
}

/// In review mode the file is still the confirmed one while the chat sends its own version.
#[test]
fn a_staged_version_of_the_request_feeds_no_panel() {
    use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
    let s = Setup::new();
    s.f.trusted("shop").set_environment_policy("dev", false, CallerPolicy { chat: Some(Access::Allow), mcp: Some(Access::Allow), ..Default::default() }).unwrap();
    s.agent_saves(json!({}));
    s.confirm_first();
    let chat = ChatWriteSession::new(ToolContext { log: Some(s.log.clone()), ..s.f.context(Caller::Chat) }, true, SharedJournal::default(), 1);
    let send = json!({"path": "shop/stats", "environment": "dev"});
    chat.run("1", "send_request", &send).unwrap();
    assert_eq!(s.collected(), 1);
    chat.run("2", "save_request", &json!({"path": "shop/stats", "request": {"url": "{{base}}/other"}})).unwrap();
    chat.run("3", "send_request", &send).unwrap();
    assert_eq!((s.collected(), s.waits("orders")), (1, false));
}

/// Like captures: what the user saves is the user's, except what was waiting before.
#[test]
fn the_users_own_changes_of_the_request_keep_the_yes() {
    let s = Setup::new();
    s.agent_saves(json!({}));
    s.confirm_first();
    s.agent_saves(json!({"name": "waiting"}));
    let user_saves = |url: &str| {
        let doc = RequestDoc { url: url.into(), ..Default::default() };
        let panels = KeptPanels::of(&s.f.ws, &path("shop/stats"));
        s.f.ws.write_request(&path("shop/stats"), &doc).unwrap();
        panels.keep(&s.f.ws, Some(&doc)).unwrap();
    };
    user_saves("{{base}}/v2/stats");
    assert_eq!((s.waits("orders"), s.waits("waiting")), (false, true));
    s.user_sends();
    assert_eq!(s.numbers("orders"), [7.]);
    save_folder_settings(&s.f.ws, &path("shop"), &FolderSettings { headers: vec![KeyValue::new("X-Team", "b")], ..Default::default() }).unwrap();
    assert_eq!((s.waits("orders"), s.waits("waiting")), (false, true));
    // Saving over what an agent made of it is no yes either.
    run(&s.agent(), "save_request", json!({"path": "shop/stats", "request": {"url": "{{base}}/other"}}));
    user_saves("{{base}}/another");
    assert!(s.waits("orders"));
}

#[test]
fn the_user_reads_what_the_request_sends_and_the_yes_is_about_that() {
    let s = Setup::new();
    s.agent_saves(json!({"environment": "dev"}));
    let PendingKind::ValuePanel(shown) = s.inbox().remove(0).kind else { panic!() };
    assert_eq!(shown.sends(), format!("GET {}", s.f.environments("shop").load("dev").unwrap().variables[0].value.clone() + "/stats"));
    assert!(s.inbox()[0].why.contains(&shown.sends()));
    run(&s.agent(), "save_request", json!({"path": "shop/stats", "request": {"url": "{{base}}/other"}}));
    assert!(confirm_shown_value_panel(&s.f.ws, &shown).unwrap_err().to_string().contains("not what was shown"));
    assert!(s.waits("orders"));
}
