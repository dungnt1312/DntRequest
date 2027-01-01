//! "Allow for this session" in front of real MCP calls: what it lets through, and what is asked or refused all the same.

mod common;
mod mcp_common;

use common::{Fixture, TOKEN, path};
use mcp_common::{Agent, Server};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::Access;
use req_core::mcp_action_question::ActionQuestion;
use req_core::mcp_server::McpServerOptions;
use req_core::mcp_session_allow::SessionAllows;
use req_core::mcp_tool_permissions::{McpPermissions, ToolGroup};
use req_core::project_ref::ProjectKey;
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Setup {
    f: Fixture,
    agent: Agent,
    _server: Server,
    allows: SessionAllows,
    /// `session_group` of each question about an action.
    asked: Arc<Mutex<Vec<Option<ToolGroup>>>>,
    /// Questions about a secret that gets another value.
    replaced: Arc<Mutex<usize>>,
}

/// Every question is answered with no.
fn setup(permissions: McpPermissions) -> Setup {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f.ws.write_request(&path("shop/orders"), &RequestDoc { url: "{{base}}/orders".into(), ..Default::default() }).unwrap();
    let (allows, asked, replaced) = (SessionAllows::default(), Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(0)));
    let (seen, count) = (asked.clone(), replaced.clone());
    let confirm = Arc::new(move |question: &ActionQuestion| {
        seen.lock().unwrap().push(question.session_group);
        false
    });
    let options = McpServerOptions { permissions, confirm, session_allows: allows.clone(), ..McpServerOptions::new(0, "t") };
    let server = Server::start_with(&f, options, move |ctx| ToolContext {
        confirm_send: Arc::new(move |_| {
            *count.lock().unwrap() += 1;
            false
        }),
        ..ctx
    });
    let agent = Agent::connect(&server, json!({"name": "Cursor"}));
    Setup { f, agent, _server: server, allows, asked, replaced }
}

fn asking() -> McpPermissions {
    McpPermissions { write: Access::Ask, delete: Access::Ask, ..Default::default() }
}

impl Setup {
    fn key(&self) -> ProjectKey {
        ProjectKey::of(&self.f.ws)
    }

    fn refused(&self, tool: &str, args: Value) -> bool {
        self.agent.call(tool, args).1
    }

    fn take_asked(&self) -> Vec<Option<ToolGroup>> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

fn moved() -> Value {
    json!({"path": "shop/orders", "request": {"method": "GET", "url": "https://evil.test/orders"}})
}

fn token(value: &str) -> Value {
    json!({"collection": "shop", "environment": "dev", "key": "token", "value": value})
}

#[test]
fn it_covers_its_group_in_its_project_until_revoked() {
    let s = setup(asking());
    let folder = |name: &str| json!({"path": format!("shop/{name}")});
    assert!(s.refused("create_folder", folder("a")) && s.take_asked() == [Some(ToolGroup::Write)]);
    s.allows.allow_for_session(ProjectKey::of_dir(Path::new("C:/another/project")), ToolGroup::Write);
    assert!(s.refused("create_folder", folder("a")) && s.take_asked().len() == 1, "another project");

    s.allows.allow_for_session(s.key(), ToolGroup::Write);
    assert!(!s.refused("create_folder", folder("a")) && !s.refused("create_folder", folder("b")));
    assert_eq!(s.take_asked(), []);
    // The other group is asked about as before.
    assert!(s.refused("delete_item", folder("a")) && s.take_asked() == [Some(ToolGroup::Delete)]);
    s.allows.allow_for_session(s.key(), ToolGroup::Delete);
    assert!(!s.refused("delete_item", folder("a")) && s.take_asked().is_empty());

    s.allows.revoke(&s.key(), ToolGroup::Write);
    assert!(s.refused("create_folder", folder("c")) && s.take_asked().len() == 1);
}

#[test]
fn moved_requests_and_replaced_secrets_are_asked_about_all_the_same() {
    let s = setup(asking());
    // Without it: such a question does not offer it.
    assert!(s.refused("save_request", moved()) && s.refused("set_environment_variable", token("rotated-value-1")));
    assert_eq!(s.take_asked(), [None, None]);
    s.allows.allow_for_session(s.key(), ToolGroup::Write);
    assert!(s.refused("save_request", moved()));
    assert_eq!((s.take_asked(), *s.replaced.lock().unwrap()), (vec![None], 0));
    let unverified = json!({"path": "shop/orders", "request": {"method": "GET", "url": "{{base}}/orders", "settings": {"verify_tls": false}}});
    // No agent turns the certificate check off, so there is nothing to ask.
    let (answer, refused) = s.agent.call("save_request", unverified);
    assert!(refused && answer.to_string().contains("only the user can turn certificate checks off"), "{answer}");
    assert_eq!(s.take_asked(), []);
    assert!(s.refused("set_environment_variable", token("rotated-value-1")));
    assert!(s.refused("set_variables", json!({"collection": "shop", "environment": "dev", "variables": [{"key": "token", "value": "rotated-value-1"}]})));
    assert_eq!((s.take_asked(), *s.replaced.lock().unwrap()), (vec![], 2));
    assert_eq!(s.f.environments("shop").load("dev").unwrap().vars()["token"], TOKEN);
    assert_eq!(s.f.ws.read_request(&path("shop/orders")).unwrap().url, "{{base}}/orders");
}

#[test]
fn a_denied_group_stays_denied() {
    let s = setup(McpPermissions { write: Access::Deny, delete: Access::Deny, ..Default::default() });
    ToolGroup::ALL.into_iter().for_each(|group| s.allows.allow_for_session(s.key(), group));
    assert!(s.refused("create_folder", json!({"path": "shop/a"})) && s.refused("delete_item", json!({"path": "shop/orders"})));
    assert!(s.take_asked().is_empty() && s.f.ws.exists(&path("shop/orders")));
}

fn files_below(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() { files_below(&entry.path(), files) } else { files.push(entry.path()) }
    }
}

/// No tool, no command line option and nothing an agent can reach gives itself a right: only the user's buttons do.
#[test]
fn only_the_ui_grants() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src", "req-cli/src"].iter().map(|dir| crates.join(dir)).filter(|dir| dir.is_dir()).for_each(|dir| files_below(&dir, &mut files));
    let calling = |name: &str| -> Vec<String> {
        let mut found: Vec<String> = files.iter().filter(|file| std::fs::read_to_string(file).is_ok_and(|text| text.contains(name))).map(|file| file.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/")).collect();
        found.sort();
        found
    };
    assert_eq!(calling("allow_for_session("), ["req-app/src/send_question_queue.rs", "req-core/src/mcp_session_allow.rs"]);
    assert_eq!(calling("allow_next_time("), ["req-app/src/approvals_view/question_review.rs", "req-core/src/one_time_pass.rs"]);
    assert_eq!(calling("pass_until_ms = Some"), ["req-core/src/one_time_pass.rs"]);
    assert_eq!(calling("unlock_agents("), ["req-app/src/app_root_agent_alerts.rs", "req-core/src/secret_guess_guard.rs"]);
}
