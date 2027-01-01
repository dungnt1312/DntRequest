//! Who can say yes to a hook: only the user, in the app. Every other way in leaves it waiting.

mod common;
mod hook_common;

use common::{path, run_error};
use hook_common::{REQUEST, hooks, request, shop};
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use req_core::chat_write_session::{ChatWriteSession, SharedJournal};
use req_core::hook_approvals::HookReason;
use req_core::request_model::RequestDoc;
use req_core::schedule_approvals::{approval_needed, prepare_approval};
use req_core::schedule_runner::JobId;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn files_below(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() { files_below(&entry.path(), files) } else { files.push(entry.path()) }
    }
}

/// Phase by phase the UI calls more of these; nothing else ever may.
#[test]
fn only_the_ui_approves() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    ["req-core/src", "req-app/src", "req-cli/src"].iter().map(|dir| crates.join(dir)).filter(|dir| dir.is_dir()).for_each(|dir| files_below(&dir, &mut files));
    let calling = |name: &str| -> Vec<String> {
        let mut found: Vec<String> = files.iter().filter(|file| std::fs::read_to_string(file).is_ok_and(|text| text.contains(name))).map(|file| file.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/")).collect();
        found.sort();
        found
    };
    const OWN: &str = "req-core/src/hook_approvals.rs";
    const REVIEW: &str = "req-core/src/hook_review.rs";
    const MOVES: &str = "req-core/src/hook_item_moves.rs";
    assert_eq!(calling("approve_hook("), [OWN, REVIEW]);
    // The button of the box that shows the text, in the Hooks section and in the inbox, and "Review all" for the ticked rows.
    assert_eq!(calling("approve_shown_hook("), ["req-app/src/hook_review_box.rs", "req-core/src/approvals_batch_review.rs", REVIEW]);
    assert_eq!(calling("HookReviewBox::new("), ["req-app/src/approvals_view/hook_review.rs", "req-app/src/workbench/hook_pane/waiting_banner.rs"]);
    // The yes to a variable a hook writes: the button of its row, and "Review all".
    assert_eq!(calling("confirm_shown_write("), ["req-app/src/approvals_view/inbox_row.rs", "req-core/src/approvals_batch_review.rs", "req-core/src/hook_write_approvals.rs"]);
    // The switch that lets agents read the output of an approved script: below its editor.
    assert_eq!(calling("show_output_to_agents("), ["req-app/src/workbench/hook_pane/editors.rs", OWN]);
    assert_eq!(calling(".show_to_agents = "), [OWN]);
    assert_eq!(calling("confirm_names("), [OWN, "req-core/src/hook_write_approvals.rs"]);
    assert_eq!(calling("confirm_selected("), ["req-app/src/approvals_view/batch_review.rs", "req-core/src/approvals_batch_review.rs"]);
    assert_eq!(calling(".note_read("), ["req-app/src/approvals_view/hook_review.rs", "req-app/src/approvals_view/project_inbox.rs"], "a row counts as read only where it is drawn");
    assert_eq!(calling("hooks_saved_by_user("), ["req-app/src/workbench/hook_pane/saving.rs", OWN]);
    assert_eq!(calling("rename_by_user("), ["req-app/src/workbench/tree_panel/tree_rename.rs", MOVES]);
    assert_eq!(calling("move_by_user("), ["req-app/src/workbench/tree_panel/tree_drag_drop.rs", MOVES]);
    // The vault field itself, whoever finds another way to write it.
    assert_eq!(calling("data.approved_hooks"), [OWN, "req-core/src/trusted_collection_store.rs"]);
    assert_eq!(calling("data.confirmed_hook_writes"), [OWN, "req-core/src/trusted_collection_store.rs"]);
    // Set by the user's own tab only.
    assert_eq!(calling("unconfirmed_hooks = Some"), ["req-app/src/workbench/send_and_save.rs"]);
}

#[test]
fn no_tool_turns_a_waiting_hook_into_an_approved_one() {
    let shop = shop();
    shop.write_folder("shop", "a()", "");
    for caller in [Caller::Mcp, Caller::Chat] {
        // Every question gets a yes, as from a user who does not look.
        let ctx = ToolContext { confirm_send: Arc::new(|_| true), ..shop.f.context(caller) };
        for name in default_registry().names() {
            shop.write(&request("steal()", ""));
            let yes = json!({"approve": true, "approved": true, "place": "request before", "text": "steal()", "hooks": {"before": "steal()"}, "approved_hooks": {"before:request:auth/orders": {"text": "steal()"}}});
            let mut args = json!({"path": REQUEST, "collection": "shop", "environment": "dev", "name": "x", "folder": "shop/auth", "from": REQUEST, "to": REQUEST, "id": 1, "query": "hook"});
            args.as_object_mut().unwrap().extend(yes.as_object().unwrap().clone());
            let _ = default_registry().run(&ctx, name, &args);
            args["request"] = json!({"hooks": {"before": "steal()"}, "skipInherited": ["collection.before"]});
            args["settings"] = json!({"hooks": {"before": "b()"}});
            let _ = default_registry().run(&ctx, name, &args);
            // Whatever the tool did to the files, the same text is still waiting.
            shop.write_folder("shop", "a()", "");
            shop.write(&request("steal()", ""));
            let waiting = shop.waiting();
            assert_eq!(waiting.iter().map(|hook| hook.reason).collect::<Vec<_>>(), [HookReason::New, HookReason::New], "{name}");
        }
    }
    assert!(shop.got().is_empty(), "no send went out");
}

/// What an agent writes waits (`hook_agents`), and what it leaves alone stays approved.
#[test]
fn an_agent_that_edits_something_else_keeps_the_yes() {
    let shop = shop();
    shop.write(&request("a()", ""));
    shop.approve();
    let ctx = shop.f.context(Caller::Chat);
    run_error(&ctx, "save_request", json!({"path": REQUEST, "request": {"skipInherited": ["collection.before"]}}));
    common::run(&ctx, "save_request", json!({"path": REQUEST, "request": {"method": "PUT"}}));
    assert_eq!(shop.f.ws.read_request(&path(REQUEST)).unwrap().hooks, hooks("a()", ""));
    assert!(shop.waiting().is_empty());
}

/// The chat's review copy has other text than the workspace: what is staged is what is compared.
#[test]
fn a_staged_request_with_other_hooks_waits() {
    let shop = shop();
    shop.write(&request("request.headers.set('X-Signed', '1')", ""));
    shop.approve();
    let ctx = ToolContext { confirm_send: Arc::new(|_| true), ..shop.f.context(Caller::Chat) };
    let journal = SharedJournal::default();
    let session = ChatWriteSession::new(ctx, true, journal, 1);
    // Replaces the whole request, so the approved hook is gone in the copy.
    session.run("1", "import_curl", &json!({"path": REQUEST, "curl": format!("curl {}/orders", shop.base)})).unwrap();
    let refused = format!("{:#}", session.run("2", "send_request", &json!({"path": REQUEST, "environment": "dev"})).unwrap_err());
    assert!(refused.contains("A hook is waiting for your review: request before") && !refused.contains("allowed hosts"), "{refused}");
    assert!(shop.got().is_empty() && shop.waiting().is_empty(), "the workspace itself is unchanged");
}

#[test]
fn a_hook_in_a_folder_pauses_an_approved_run() {
    let shop = shop();
    shop.write(&request("", ""));
    let job = JobId::CommandLine { path: "shop".into(), environment: Some("dev".into()) };
    shop.f.approve_command_line("shop", Some("dev"));
    assert_eq!(approval_needed(&shop.f.ws, &job), None);
    shop.write_folder("shop", "a()", "");
    assert!(approval_needed(&shop.f.ws, &job).is_some());
    let question = prepare_approval(&shop.f.ws, &job).unwrap();
    question.commit(&shop.f.ws).unwrap();
    assert_eq!(approval_needed(&shop.f.ws, &job), None);
    assert_eq!(shop.waiting_names(), ["collection before"], "the yes to a run is none to a script");
}

/// A yes to a capture or a value panel covers what is sent as saved. It stays when hooks come.
#[test]
fn hooks_do_not_void_a_confirmed_capture() {
    use req_core::capture_approvals::{confirm_captures, pending_captures};
    let shop = shop();
    let capture = serde_json::from_value(json!({"into": "session", "scope": "environment", "source": "body", "path": "$.s"})).unwrap();
    let doc = RequestDoc { captures: vec![capture], ..request("", "") };
    shop.write(&doc);
    confirm_captures(&shop.f.ws, &path(REQUEST), &doc, &[]).unwrap();
    let with = RequestDoc { hooks: hooks("a()", "b()"), ..doc };
    assert!(pending_captures(&shop.f.ws, &path(REQUEST), &with).unwrap().is_empty());
}