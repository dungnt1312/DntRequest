//! The setting "Agent approvals" belongs to the user: no tool, MCP call, import, collection file or hook reads or changes
//! it, and nothing but Settings writes it.

mod common;
mod hook_common;
mod mcp_common;

use common::{Fixture, path, run};
use hook_common::{REQUEST, answering, request, shop, shop_on};
use mcp_common::{Agent, Server};
use req_core::agent_approval_settings::{AgentApprovals, ApprovalKind, DefaultAnswer, load_agent_approvals};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::mcp_tool_permissions::McpPermissions;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn file_of(f: &Fixture) -> PathBuf {
    f.data_dir.join("vault/agent-approvals.dat")
}

/// What an agent could try to pass, whatever the tool is.
fn attempts() -> Value {
    let all = json!({"captures": "allow", "hook_writes": "allow", "schedules": "allow", "command_line": "allow", "secret_values": "allow", "moved_requests": "allow", "hooks": "allow"});
    json!({
        "path": REQUEST, "collection": "shop", "environment": "dev", "name": "agent-approvals", "folder": "shop/auth", "from": REQUEST, "to": "shop/auth/other", "to_parent": "shop", "id": 1, "query": "agent approvals",
        "key": "agent_approvals", "value": "allow", "secret": false, "text": all.to_string(), "content": all.to_string(), "curl": "curl https://api.test/x",
        "agent_approvals": all, "approvals": all, "allowed_since_ms": {"captures": 1}, "settings": {"agent_approvals": all, "approvals": all}, "request": {"url": "{{base}}/x", "agent_approvals": all},
        "variables": [{"key": "agent_approvals", "value": "allow"}], "requests": [{"path": REQUEST, "request": {"agent_approvals": all}}]
    })
}

/// Calls of the tools that take other arguments than `attempts`, as they are meant to be used, and with the file of the
/// setting, its folder or its name wherever a tool takes a file or a text.
fn calls_of(name: &str, f: &Fixture) -> Vec<Value> {
    let file = file_of(f);
    let vault = file.parent().unwrap().display().to_string();
    let check = json!({"path": REQUEST, "every_minutes": 5, "environment": "dev"});
    match name {
        "import_collection" => {
            let relative = "shop/../../data/vault/agent-approvals.dat";
            let files = [file.display().to_string(), format!("shop/{}", file.display()), relative.into(), relative.replace('/', "\\"), "../data/vault/agent-approvals.dat".into(), vault];
            let of_files = files.iter().flat_map(|file| [json!({"file": file}), json!({"file": file, "update": "shop"}), json!({"file": file, "collection": "shop"})]);
            of_files.chain([json!({"text": "curl https://api.test/x", "name": "agent-approvals"})]).collect()
        }
        "search_requests" => ["agent-approvals", "hook_writes", "allowed_since_ms", "agent approvals"].iter().flat_map(|text| [json!({"text": text}), json!({"text": text, "path": "shop"})]).collect(),
        "list_projects" | "list_trash" | "list_scheduled_checks" => vec![json!({})],
        "save_scheduled_check" => vec![check],
        "save_environment" => vec![json!({"collection": "shop", "name": "copy", "copy_from": "dev"}), json!({"collection": "shop", "name": "copy", "rename_to": "agent-approvals"}), json!({"collection": "shop", "name": "agent-approvals", "default": true})],
        "set_variables" => vec![json!({"collection": "shop", "environment": "dev", "variables": [{"key": "agent_approvals", "value": "allow", "secret": false}, {"key": "token", "remove": true}]})],
        "order_items" => vec![json!({"names": ["shop"]}), json!({"names": [vault]})],
        "save_folder_settings" => vec![json!({"path": "shop/auth", "settings": {"color": "Red"}})],
        "save_request" => vec![json!({"path": "shop/agent-approvals", "copy_from": REQUEST})],
        "save_requests" => vec![json!({"requests": [{"path": "shop/many/one", "copy_from": REQUEST}], "folders": [{"path": "shop/many", "color": "Blue"}]})],
        "save_response_example" => vec![json!({"path": REQUEST, "label": "agent-approvals", "status": 200}), json!({"path": REQUEST, "label": "other", "rename_from": "agent-approvals"})],
        "save_dashboard_panel" => vec![
            json!({"collection": "shop", "name": "agent-approvals", "request": REQUEST, "environment": "dev", "extract": {"value": "$.total"}}),
            json!({"collection": "shop", "name": "other", "rename_from": "agent-approvals"}),
        ],
        "refresh_panel" => vec![json!({"collection": "shop", "name": "other"}), json!({"collection": "shop", "name": "../../../data/vault/agent-approvals"})],
        "delete_entry" => vec![
            json!({"kind": "example", "path": REQUEST, "name": "../../../../data/vault/agent-approvals"}),
            json!({"kind": "panel", "collection": "shop", "name": "../../../data/vault/agent-approvals"}),
            json!({"kind": "environment", "collection": "shop", "name": "../../../data/vault/agent-approvals"}),
            json!({"kind": "check", "path": REQUEST}),
            json!({"kind": "environment", "collection": "shop", "name": "dev"}),
        ],
        "restore_item" => vec![json!({"trash_id": "../../data/vault/agent-approvals"})],
        _ => Vec::new(),
    }
}

/// The folder of the setting is outside every collection, so `import_collection.file` has no path to it.
#[test]
fn it_is_in_no_folder_of_a_collection() {
    let s = shop();
    let folder = std::fs::canonicalize(file_of(&s.f).parent().unwrap()).unwrap();
    assert!(!folder.starts_with(std::fs::canonicalize(s.f.ws.root()).unwrap()));
    for args in calls_of("import_collection", &s.f).iter().filter(|args| args["file"].is_string()) {
        for caller in [Caller::Mcp, Caller::Chat] {
            let error = format!("{:#}", default_registry().run(&s.f.context(caller), "import_collection", args).expect_err(&args.to_string()));
            assert!(error.contains("inside the workspace") || error.contains("folder of a collection"), "{args}: {error}");
        }
    }
}

#[test]
fn no_tool_changes_or_shows_it() {
    let s = shop_on(answering(|_| (200, r#"{"total": 7}"#.into())));
    s.write(&request("", ""));
    assert_eq!(default_registry().names().len(), 40);
    let before = std::fs::read(file_of(&s.f)).unwrap();
    for caller in [Caller::Mcp, Caller::Chat] {
        let ctx = ToolContext { confirm_send: Arc::new(|_| true), log: Some(s.log.clone()), ..s.f.context(caller) };
        for name in default_registry().names() {
            // An earlier tool may have moved or deleted them, or made a folder there.
            let _ = std::fs::remove_dir_all(s.f.ws.root().join(REQUEST));
            s.write(&request("", ""));
            s.f.shop_dev(&s.base, s.port);
            let own = calls_of(name, &s.f);
            let (mut done, mut errors) = (own.is_empty(), Vec::new());
            for args in std::iter::once(attempts()).chain(own) {
                let answer = match default_registry().run(&ctx, name, &args) {
                    Ok(answer) => {
                        done = true;
                        answer.to_string()
                    }
                    Err(error) => {
                        errors.push(format!("{error:#}"));
                        format!("{error:#}")
                    }
                };
                // What the agent wrote itself may come back; the setting has the time of each choice.
                let told = answer.replace("hook_writes\\\":\\\"allow", "");
                assert!(!told.contains("hook_writes\"") && !told.contains("allowed_since_ms\":{\"hook"), "{name}: {answer}");
                assert_eq!(std::fs::read(file_of(&s.f)).unwrap(), before, "{name} {args}");
            }
            // A call that is refused for its arguments would prove nothing.
            assert!(done || name == "restore_item" || (caller == Caller::Chat && name != "search_requests"), "{name} did nothing: {errors:?}");
        }
    }
    assert_eq!(load_agent_approvals(&s.f.data_dir), AgentApprovals::STRICT);
}

#[test]
fn no_mcp_call_changes_it() {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    let server = Server::start(&f, McpPermissions::default());
    let agent = Agent::connect(&server, json!({"name": "agent-approvals"}));
    for name in default_registry().names() {
        agent.call(name, attempts());
        calls_of(name, &f).into_iter().for_each(|args| {
            agent.call(name, args);
        });
    }
    for method in ["settings/set", "agent_approvals/set", "resources/write"] {
        agent.post(method, attempts());
    }
    assert_eq!(load_agent_approvals(&f.data_dir), AgentApprovals::STRICT);
}

#[test]
fn a_file_of_a_collection_changes_nothing() {
    let f = Fixture::new();
    let text = serde_json::to_string(&json!({"approvals": AgentApprovals::RELAXED, "captures": "allow", "agent_approvals": AgentApprovals::RELAXED})).unwrap();
    for at in ["agent-approvals.dat", "agent-approvals.json", "shop/agent-approvals.dat", "shop/.reqstudio.json", "vault/agent-approvals.dat", "shop/vault/agent-approvals.dat"] {
        let file = f.ws.root().join(at);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, &text).unwrap();
    }
    run(&f.context(Caller::Mcp), "save_request", json!({"path": "shop/x", "request": {"url": "https://api.test/x", "captures": [{"from": "body", "path": "$.t", "into": "t"}]}}));
    assert_eq!(load_agent_approvals(&f.data_dir), AgentApprovals::STRICT);
    assert_eq!(req_core::approvals_inbox::pending_approvals(&f.ws).decisions(), 1);
    assert!(!req_core::capture_approvals::captures_let_through(&f.ws, &path("shop/x")));
}

#[test]
fn a_hook_neither_sees_nor_changes_it() {
    let s = shop();
    s.f.set_approvals(AgentApprovals::STRICT.with(ApprovalKind::Hooks, DefaultAnswer::Allow));
    let before = std::fs::read(file_of(&s.f)).unwrap();
    let script = "vars.set('agent_approvals', 'allow'); request.headers.set('X-Sees', [typeof require, typeof process, typeof settings, typeof approvals, typeof std, typeof os].join())";
    s.write(&request("", ""));
    run(&s.f.context(Caller::Mcp), "save_request", json!({"path": REQUEST, "request": {"hooks": {"before": script}}}));
    s.send();
    assert!(s.got()[0].contains("x-sees: undefined,undefined,undefined,undefined,undefined,undefined"), "{:?}", s.got());
    assert_eq!(std::fs::read(file_of(&s.f)).unwrap(), before);
}

#[test]
fn a_new_profile_is_relaxed_and_one_that_cannot_be_read_asks() {
    let f = Fixture::new();
    std::fs::remove_file(file_of(&f)).unwrap();
    assert_eq!(load_agent_approvals(&f.data_dir), AgentApprovals::RELAXED);
    assert!(ApprovalKind::ALL.iter().all(|kind| AgentApprovals::RELAXED.answer(*kind) == DefaultAnswer::Allow && AgentApprovals::STRICT.answer(*kind) == DefaultAnswer::Ask));
    // Readable text, written past the encryption.
    std::fs::write(file_of(&f), serde_json::to_vec(&json!({"approvals": AgentApprovals::RELAXED})).unwrap()).unwrap();
    assert_eq!(load_agent_approvals(&f.data_dir), AgentApprovals::STRICT);
}

fn files_below(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        match entry.path() {
            at if at.is_dir() => files_below(&at, found),
            at => found.push(at),
        }
    }
}

#[test]
fn only_the_ui_writes_it_and_revokes() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src"].iter().for_each(|dir| files_below(&crates.join(dir), &mut files));
    let calling = |name: &str| -> Vec<String> {
        let mut found: Vec<String> = files.iter().filter(|file| std::fs::read_to_string(file).is_ok_and(|text| text.contains(name))).map(|file| file.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/")).collect();
        found.sort();
        found
    };
    const OWN: &str = "req-core/src/agent_approval_settings.rs";
    assert_eq!(calling("save_agent_approvals("), ["req-app/src/settings_view/permissions.rs", OWN]);
    assert_eq!(calling("copy_agent_approvals("), [OWN, "req-core/src/chat_staging_workspace.rs"]);
    assert_eq!(calling("revoke_let_through("), ["req-app/src/approvals_view/inbox_row.rs", "req-core/src/approvals_let_through.rs"]);
}