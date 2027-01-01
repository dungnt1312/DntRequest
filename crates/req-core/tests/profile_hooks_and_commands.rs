//! One folder open in two profiles: the yes to a hook, the command of a secret and the values it gave belong to the
//! profile they were made in. The other one has neither them nor the right to use them.

mod command_common;
mod common;
mod profile_common;

use command_common::{VALUE, fixture_command, server};
use common::path;
use profile_common::{AppData, holding};
use req_core::agent_approval_settings::{AgentApprovals, save_agent_approvals};
use req_core::caller_policy::Caller;
use req_core::collection_environment_store::CollectionEnvironments;
use req_core::environment_store::{EnvVar, Environment};
use req_core::hook_approvals::approve_hook;
use req_core::hook_chain::hooks_of_request;
use req_core::request_hooks::Hooks;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::send_gateway::{SendContext, SendOutcome, send_saved};
use req_core::trusted_collection_store::TrustedCollection;
use req_core::workspace_store::Workspace;
use std::path::Path;
use std::sync::Arc;

const HOOK: &str = "console.log('marker-of-the-hook')";

fn approve(ws: &Workspace, doc: &RequestDoc) {
    for hook in hooks_of_request(ws, &path("shop/orders"), doc).unwrap().waiting {
        approve_hook(ws, "shop", &hook.place, &hook.now).unwrap();
    }
}

fn send(ws: &Workspace, doc: &RequestDoc) -> SendOutcome {
    send_saved(&SendContext::new(ws.clone(), Arc::new(|_| true)), &path("shop/orders"), doc, Some("dev"), Caller::User)
}

fn error_of(outcome: &SendOutcome) -> &str {
    outcome.record().error.as_deref().unwrap_or_default()
}

#[test]
fn hook_approvals_commands_and_their_values_stay_in_their_data_root() {
    let app = AppData::new();
    let (home, work) = (app.store.dirs().default_root(), app.root(&app.create("Work")));
    let shared = app.base.join("collections");
    std::fs::create_dir_all(shared.join("shop")).unwrap();
    let open = |data: &Path| Workspace::open(&shared).unwrap().with_data_dir(data);
    let (at_home, at_work) = (open(&home), open(&work));
    // Both of these users read each script first.
    for data in [&home, &work] {
        save_agent_approvals(data, AgentApprovals::STRICT, &[]).unwrap();
    }
    let (port, seen) = server(Default::default());
    let runs = app.base.join("runs");
    let count = || std::fs::read_to_string(&runs).map_or(0, |text| text.lines().count());

    let base = EnvVar { secret: false, ..EnvVar::new("base", format!("http://127.0.0.1:{port}")) };
    let store = CollectionEnvironments::open(&at_home, "shop").unwrap();
    store.save(&Environment { name: "dev".into(), variables: vec![base], ..Default::default() }).unwrap();
    store.save_command("dev", "token", fixture_command(&["count", runs.to_str().unwrap(), "0", VALUE])).unwrap();
    for ws in [&at_home, &at_work] {
        TrustedCollection::open(ws, "shop").unwrap().set_allowed_hosts(vec![format!("127.0.0.1:{port}")]).unwrap();
    }
    let doc = RequestDoc { url: "{{base}}/orders".into(), headers: vec![KeyValue::new("X-Key", "{{token}}")], hooks: Hooks { before: HOOK.into(), after: String::new(), ..Default::default() }, ..Default::default() };
    at_home.write_request(&path("shop/orders"), &doc).unwrap();
    approve(&at_home, &doc);
    let sent = send(&at_home, &doc);
    assert!(matches!(sent, SendOutcome::Sent { .. }) && count() == 1, "{sent:?}");

    // The text of the hook, the definition, the value and the folder the command ran in.
    for made in ["marker-of-the-hook", "req_command_fixture", &format!("{VALUE}1")] {
        assert_eq!((holding(&home, made).len(), holding(&work, made).len()), (1, 0), "{made}");
    }
    assert!(home.join("command-folders").is_dir() && !work.join("command-folders").exists());

    let refused = send(&at_work, &doc);
    assert!(matches!(refused, SendOutcome::Blocked { .. }) && error_of(&refused).contains("waiting for your review"), "{refused:?}");
    approve(&at_work, &doc);
    let without = send(&at_work, &doc);
    assert!(matches!(without, SendOutcome::Failed { .. }) && error_of(&without).contains("token"), "{without:?}");
    assert_eq!((count(), seen.lock().unwrap().len()), (1, 1), "nothing ran or was sent for the other profile");
    assert!(CollectionEnvironments::open(&at_work, "shop").unwrap().command_of("dev", "token").unwrap().is_none());
    assert_eq!(holding(&work, "marker-of-the-hook").len(), 1, "its own yes");
    assert!(holding(&work, VALUE).is_empty());
}
