//! How long a write of an MCP agent takes in small and large workspaces. A measurement, not a check: it asserts no
//! time and is left out of normal runs. What must not be read is checked in `agent_write_reads_tests`.
//! `cargo test -p req-core --test mcp_write_speed -- --ignored --nocapture`

mod common;

use common::{Fixture, path};
use req_core::api_tool_registry::ToolContext;
use req_core::caller_policy::{Access, Caller};
use req_core::chat_outbound_redaction::workspace_secrets;
use req_core::dashboard_panel_store::list_panels;
use req_core::environment_store::{EnvVar, Environment};
use req_core::mcp_action_question::refuse_all;
use req_core::mcp_server::{ToolGate, handle_gated_message};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_log_store::RequestLog;
use req_core::request_model::RequestDoc;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Instant;

const ROUNDS: usize = 9;

/// `requests` spread over `collections`, each with its store in the vault; every third has a secret.
fn workspace(collections: usize, requests: usize) -> Fixture {
    let f = Fixture::new();
    std::fs::remove_dir(f.ws.root().join("shop")).unwrap();
    for c in 0..collections {
        let name = format!("api{c:02}");
        std::fs::create_dir_all(f.ws.root().join(&name)).unwrap();
        f.trusted(&name);
        if c % 3 == 0 {
            let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", "https://api.test") }, EnvVar::new("token", format!("secret-value-{c:04}"))];
            f.environments(&name).save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
        }
    }
    for r in 0..requests {
        let doc = RequestDoc { url: format!("https://api.test/items/{r}"), docs: "What an imported request says about itself. ".repeat(20), ..Default::default() };
        f.ws.write_request(&path(&format!("api{:02}/group{}/r{r}", r % collections, r / collections % 4)), &doc).unwrap();
    }
    f
}

/// The middle one of `ROUNDS` runs, in milliseconds.
fn median(mut run: impl FnMut(usize)) -> f64 {
    let mut times: Vec<f64> = (0..ROUNDS)
        .map(|round| {
            let started = Instant::now();
            run(round);
            started.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[ROUNDS / 2]
}

#[test]
#[ignore = "a measurement: prints times and checks none"]
fn time_of_a_write_by_size_of_the_workspace() {
    println!("collections requests | save_request create_folder | parts, once each: tree workspace_secrets list_panels requests_of_one_collection   (ms, median of {ROUNDS})");
    for (collections, requests) in [(1, 0), (43, 0), (14, 540), (43, 540), (43, 1700)] {
        let f = workspace(collections, requests);
        let log = Arc::new(RequestLog::open(&f.dir.join("log.sqlite")).unwrap());
        let ctx = ToolContext { log: Some(log.clone()), ..f.context(Caller::Mcp) };
        let permissions = McpPermissions { write: Access::Allow, ..Default::default() };
        let gate = ToolGate { permissions, confirm: refuse_all(), session_allows: Default::default(), calls: Default::default(), journal: Default::default(), log: Some(log) };
        let call = |tool: &str, arguments: Value| {
            let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}});
            let answer = handle_gated_message(&message, &|_| Ok(ctx.clone()), &gate).unwrap();
            assert_eq!(answer["result"]["isError"], false, "{answer}");
        };
        let save = median(|n| call("save_request", json!({"path": format!("api00/new/s{n}"), "request": {"url": "https://api.test/new"}})));
        let folder = median(|n| call("create_folder", json!({"path": format!("api00/folder{n}")})));
        let tree = median(|_| drop(f.ws.tree().unwrap()));
        let secrets = median(|_| drop(workspace_secrets(&f.ws).unwrap()));
        let panels = median(|_| drop(list_panels(&f.ws).unwrap()));
        let own: Vec<_> = f.ws.request_paths().unwrap().into_iter().filter(|p| p.collection() == "api00").collect();
        let one = median(|_| own.iter().for_each(|p| drop(f.ws.read_request(p).unwrap())));
        println!("{collections:>11} {requests:>8} | {save:>12.1} {folder:>13.1} | {tree:>6.1} {secrets:>17.1} {panels:>11.1} {one:>26.1}");
    }
}
