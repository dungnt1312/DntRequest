//! What a write of an agent reads. The secrets of the whole workspace are collected about nine times in one call, so
//! whatever that reads for every request makes each write slower as the workspace grows. Counted, not timed.

use crate::agent_tool_gate::{UNREADABLE, run_gated};
use crate::api_tool_registry::{ToolContext, default_registry};
use crate::caller_policy::{Access, Caller};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::common::{Fixture, TOKEN, path};
use crate::dashboard_panel_store::{collections, list_panels};
use crate::environment_store::{EnvVar, Environment};
use crate::mcp_action_question::refuse_all;
use crate::mcp_server::{ToolGate, handle_gated_message};
use crate::mcp_tool_permissions::McpPermissions;
use crate::request_log_store::RequestLog;
use crate::request_model::RequestDoc;
use crate::secret_guess_guard::{GUESS_LOCKED, GUESS_REFUSED, MAX_HITS};
use crate::workspace_store::{REQUEST_READS, TreeNode};
use serde_json::{Value, json};
use std::sync::Arc;

/// Request files read by `run`, which stays on this thread.
fn reads(run: impl FnOnce()) -> usize {
    let before = REQUEST_READS.get();
    run();
    REQUEST_READS.get() - before
}

/// `shop` with a secret and one request, beside a collection with `others` requests.
fn shop_beside(others: usize) -> Fixture {
    let f = Fixture::new();
    f.shop_dev("https://api.shop.test", 443);
    f.ws.write_request(&path("shop/ping"), &RequestDoc::default()).unwrap();
    f.trusted("shop");
    std::fs::create_dir_all(f.ws.root().join("other")).unwrap();
    for n in 0..others {
        f.ws.write_request(&path(&format!("other/folder/r{n}")), &RequestDoc::default()).unwrap();
    }
    f
}

#[test]
fn secrets_and_panels_are_found_without_reading_a_request() {
    let f = shop_beside(5);
    assert_eq!(reads(|| assert_eq!(workspace_secrets(&f.ws).unwrap().mask(TOKEN), "{{token}}")), 0);
    assert_eq!(reads(|| assert!(list_panels(&f.ws).unwrap().is_empty())), 0);
}

#[test]
fn a_write_reads_no_request_of_another_collection() {
    let writes = [
        ("create_folder", json!({"path": "shop/new"})),
        ("save_request", json!({"path": "shop/orders", "request": {"url": "https://api.shop.test/orders"}})),
    ];
    let reads_beside = |others: usize| {
        let f = shop_beside(others);
        let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
        let ctx = ToolContext { log: Some(log.clone()), ..f.context(Caller::Mcp) };
        let permissions = McpPermissions { write: Access::Allow, ..Default::default() };
        let gate = ToolGate { permissions, confirm: refuse_all(), session_allows: Default::default(), calls: Default::default(), journal: Default::default(), log: Some(log) };
        writes.clone().map(|(tool, arguments): (&str, Value)| {
            let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}});
            reads(|| {
                let answer = handle_gated_message(&message, &|_| Ok(ctx.clone()), &gate).unwrap();
                assert_eq!(answer["result"]["isError"], false, "{answer}");
            })
        })
    };
    let alone = reads_beside(0);
    assert!(alone.iter().all(|reads| *reads > 0), "its own collection is read, on this thread: {alone:?}");
    assert_eq!(reads_beside(20), alone);
}

/// With a folder that cannot be listed, nobody can tell which hosts the requests of the collection went to before,
/// so a new one would not be noted as written by an agent. Other collections are not concerned.
#[cfg(windows)]
#[test]
fn no_write_into_a_collection_that_cannot_be_listed() {
    let f = shop_beside(1);
    let locked = f.ws.root().join("shop/locked");
    std::fs::create_dir_all(&locked).unwrap();
    let everyone = |args: [&str; 2]| assert!(std::process::Command::new("icacls").arg(&locked).args(args).output().unwrap().status.success());
    let save = |to: &str| {
        let args = json!({"path": to, "request": {"url": "https://new.host.test/x"}});
        run_gated(&f.context(Caller::Mcp), "save_request", &args, |args| default_registry().run(&f.context(Caller::Mcp), "save_request", args))
    };
    everyone(["/deny", "*S-1-1-0:(RD)"]);
    let unlisted = std::fs::read_dir(&locked).is_err();
    let (inside, beside) = (save("shop/new"), save("other/new"));
    everyone(["/remove:d", "*S-1-1-0"]);
    assert!(unlisted, "the folder is really locked");
    assert_eq!(inside.unwrap_err().to_string(), UNREADABLE);
    assert!(!f.ws.exists(&path("shop/new")) && beside.is_ok());
    assert!(save("shop/new").is_ok());
}

/// A collection that cannot be listed is no way around the lock: a secret written out counts there as anywhere, before
/// anybody looks at the folders, and a locked agent is told so.
#[cfg(windows)]
#[test]
fn guesses_count_and_lock_where_nothing_can_be_listed() {
    let f = shop_beside(0);
    let locked = f.ws.root().join("shop/locked");
    std::fs::create_dir_all(&locked).unwrap();
    let everyone = |args: [&str; 2]| assert!(std::process::Command::new("icacls").arg(&locked).args(args).output().unwrap().status.success());
    let save = |url: &str| {
        let args = json!({"path": "shop/new", "request": {"url": url}});
        run_gated(&f.context(Caller::Mcp), "save_request", &args, |args| default_registry().run(&f.context(Caller::Mcp), "save_request", args)).unwrap_err().to_string()
    };
    everyone(["/deny", "*S-1-1-0:(RD)"]);
    let plain = save("https://new.host.test/x");
    let guesses: Vec<String> = (0..MAX_HITS).map(|_| save(&format!("https://new.host.test/{TOKEN}"))).collect();
    let after = save("https://new.host.test/x");
    everyone(["/remove:d", "*S-1-1-0"]);
    assert!(plain == UNREADABLE && after.starts_with(GUESS_LOCKED), "{plain} {after}");
    assert!(guesses.iter().all(|answer| answer.starts_with(GUESS_REFUSED)), "{guesses:?}");
    // Nor does the folder being readable again end the lock.
    assert!(save("https://new.host.test/x").starts_with(GUESS_LOCKED));
}

/// Whatever a collection holds, and whether the tree shows it, its secrets are hidden.
#[test]
fn the_secrets_of_every_collection_are_found() {
    let f = Fixture::new();
    let names = ["shop", "empty", "only app files", "deep", "Environments of old", "v1.2", "zz.examples"];
    for (n, name) in names.iter().enumerate() {
        std::fs::create_dir_all(f.ws.root().join(name)).unwrap();
        let variables = vec![EnvVar::new(format!("key{n}"), format!("value-of-collection-{n}"))];
        f.environments(name).save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    }
    std::fs::create_dir_all(f.ws.root().join("only app files/dashboards")).unwrap();
    std::fs::write(f.ws.root().join("only app files/dashboards/checks.json"), "[]").unwrap();
    // The vault keeps the secret without the file.
    std::fs::remove_dir_all(f.ws.root().join("empty/environments")).unwrap();
    f.ws.write_request(&path("deep/a/b/c/request"), &RequestDoc::default()).unwrap();
    std::fs::write(f.ws.root().join("deep/a/damaged.req.json"), "no JSON").unwrap();
    // Neither a file nor a folder of the app at the top is a collection.
    f.ws.write_request(&path("at the top"), &RequestDoc::default()).unwrap();
    for reserved in ["environments", ".trash"] {
        std::fs::create_dir_all(f.ws.root().join(reserved)).unwrap();
    }
    std::fs::write(f.ws.root().join("order.json"), r#"["v1.2", "shop"]"#).unwrap();

    let folder = |node| if let TreeNode::Folder { path, .. } = node { Some(path.to_string()) } else { None };
    let shown: Vec<String> = f.ws.tree().unwrap().into_iter().filter_map(folder).collect();
    assert_eq!((collections(&f.ws).unwrap(), shown.len()), (shown, names.len()), "the folders at the top of the tree, in its order");
    let secrets = workspace_secrets(&f.ws).unwrap();
    for n in 0..names.len() {
        assert_eq!(secrets.mask(&format!("value-of-collection-{n}")), format!("{{{{key{n}}}}}"), "{}", names[n]);
    }

    let vault = f.data_dir.join("vault").join(format!("{}.vault", f.trusted("deep").id()));
    let stored = std::fs::read(&vault).unwrap();
    std::fs::write(&vault, b"garbage").unwrap();
    assert!(workspace_secrets(&f.ws).is_err(), "one unreadable vault is enough");
    std::fs::write(&vault, stored).unwrap();
    assert!(workspace_secrets(&f.ws).is_ok());
    std::fs::remove_dir_all(f.ws.root()).unwrap();
    assert!(workspace_secrets(&f.ws).is_err(), "no list of collections");
}
