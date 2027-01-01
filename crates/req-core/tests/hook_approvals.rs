//! A hook runs only after the user's yes to exactly its text at exactly its place.

mod common;
mod hook_common;

use common::path;
use hook_common::{REQUEST, Shop, error_of, request, shop};
use req_core::hook_approvals::{HookReason, approve_hook, hooks_saved_by_user, waiting_hook};
use req_core::hook_item_moves::{move_by_user, rename_by_user};
use req_core::request_hooks::{HookPlace, HookSlot, skip_text};
use req_core::request_model::RequestDoc;
use req_core::send_gateway::SendOutcome;
use req_core::workspace_store::Workspace;

const SCRIPT: &str = "request.headers.set(\"X-Ran\", \"yes\");\nconsole.log(1);";

fn before() -> HookPlace {
    HookPlace::request(&path(REQUEST), HookSlot::Before)
}

fn reasons(shop: &Shop) -> Vec<HookReason> {
    shop.waiting().iter().map(|hook| hook.reason).collect()
}

fn assert_refused(shop: &Shop, place: &str) {
    let sent = shop.got().len();
    let outcome = shop.send();
    assert!(matches!(outcome, SendOutcome::Blocked { .. }), "{outcome:?}");
    assert_eq!(error_of(&outcome), format!("A hook is waiting for your review: {place}"));
    assert_eq!(shop.got().len(), sent, "nothing was sent");
}

fn ran(shop: &Shop) -> bool {
    let outcome = shop.send();
    assert_eq!(error_of(&outcome), "");
    shop.got().last().unwrap().contains("x-ran: yes")
}

#[test]
fn any_changed_byte_waits() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    assert_eq!(reasons(&shop), [HookReason::New]);
    shop.approve();
    assert!(shop.waiting().is_empty() && ran(&shop));
    for changed in [format!("{SCRIPT} "), format!("{SCRIPT}\n"), SCRIPT.replace('1', "2"), SCRIPT.replace("X-Ran", "x-ran"), SCRIPT.replace('\n', "\r"), format!("\u{feff}{SCRIPT}"), SCRIPT.replace("log(1", "log(\u{200b}1")] {
        shop.write(&request(&changed, ""));
        let waiting = shop.waiting();
        assert_eq!(waiting.iter().map(|hook| (hook.reason, hook.approved.as_deref())).collect::<Vec<_>>(), [(HookReason::Changed, Some(SCRIPT))], "{changed:?}");
        assert_refused(&shop, "request before");
    }
    // The same text in the other slot is another decision.
    shop.write(&request(SCRIPT, SCRIPT));
    assert_eq!(shop.waiting_names(), ["request after"]);
}

#[test]
fn line_ends_changed_by_git_do_not_wait() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    shop.write(&request(&SCRIPT.replace('\n', "\r\n"), ""));
    assert!(shop.waiting().is_empty() && ran(&shop));
}

#[test]
fn a_removed_hook_waits() {
    let shop = shop();
    shop.write(&request("", ""));
    shop.write_folder("shop", SCRIPT, "");
    shop.approve();
    assert!(ran(&shop));
    for gone in ["", "\n  "] {
        shop.write_folder("shop", gone, "");
        assert_eq!(reasons(&shop), [HookReason::Removed]);
        assert_refused(&shop, "collection before");
    }
    let place = HookPlace::folder(&path("shop"), HookSlot::Before);
    approve_hook(&shop.f.ws, "shop", &place, "").unwrap();
    assert!(!ran(&shop));
    // The yes to its absence is none to its return.
    shop.write_folder("shop", SCRIPT, "");
    assert_eq!(reasons(&shop), [HookReason::New]);
    assert!(approve_hook(&shop.f.ws, "shop", &place, "").is_err());
}

#[test]
fn a_changed_skip_list_waits() {
    let shop = shop();
    let doc = |skip: &[&str]| RequestDoc { skip_inherited: skip.iter().map(|name| name.to_string()).collect(), ..request("", "") };
    shop.write(&doc(&[]));
    shop.write_folder("shop", SCRIPT, "");
    shop.write_folder("shop/auth", "console.log(2)", "");
    shop.approve();
    assert!(ran(&shop));
    shop.write(&doc(&["collection.before"]));
    assert_eq!(reasons(&shop), [HookReason::SkipChanged]);
    assert_refused(&shop, "list of skipped hooks");
    shop.approve();
    assert!(!ran(&shop), "the skipped one does not run");
    // Order and case say nothing; another entry, or none, does.
    shop.write(&doc(&["Collection.Before", ""]));
    assert!(shop.waiting().is_empty());
    shop.write(&doc(&["auth.before", "collection.before"]));
    assert_eq!(reasons(&shop), [HookReason::SkipChanged]);
    shop.write(&doc(&[]));
    assert_eq!(reasons(&shop), [HookReason::SkipChanged]);
}

#[test]
fn a_hook_edited_on_disk_waits_on_the_next_send() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    assert!(ran(&shop));
    let file = shop.f.ws.root().join(format!("{REQUEST}.req.json"));
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace("yes", "no")).unwrap();
    assert_refused(&shop, "request before");
}

/// Also onto the same computer, where the vault of the first one is at hand.
#[test]
fn a_copied_project_runs_nothing() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    let copy = shop.f.dir.join("copy");
    for file in ["collection.json", "auth/orders.req.json"] {
        let to = copy.join("shop").join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(shop.f.ws.root().join("shop").join(file), to).unwrap();
    }
    let ws = Workspace::open(&copy).unwrap().with_data_dir(&shop.f.data_dir);
    assert_eq!(waiting_hook(&ws, "shop", &before(), SCRIPT).unwrap().unwrap().reason, HookReason::New);
    assert!(shop.waiting().is_empty(), "the first one keeps its yes");
}

#[test]
fn a_rename_in_the_app_keeps_the_yes() {
    let shop = shop();
    let ws = &shop.f.ws;
    shop.write(&request(SCRIPT, ""));
    shop.write_folder("shop/auth", "console.log(2)", "");
    shop.approve();
    rename_by_user(ws, &path(REQUEST), &path("shop/auth/sales")).unwrap();
    assert!(shop.waiting_at("shop/auth/sales").is_empty());
    rename_by_user(ws, &path("shop/auth"), &path("shop/login")).unwrap();
    assert!(shop.waiting_at("shop/login/sales").is_empty());
    move_by_user(ws, &path("shop/login/sales"), Some(&path("shop")), None).unwrap();
    assert!(shop.waiting_at("shop/sales").is_empty());
    rename_by_user(ws, &path("shop"), &path("store")).unwrap();
    assert!(shop.waiting_at("store/sales").is_empty(), "the collection keeps its vault");
    // Into another collection, which has a vault of its own.
    std::fs::create_dir_all(ws.root().join("other")).unwrap();
    move_by_user(ws, &path("store/sales"), Some(&path("other")), None).unwrap();
    assert!(shop.waiting_at("other/sales").is_empty());
    // The place it left has no yes any more, and one that waited goes on waiting.
    ws.write_request(&path("store/sales"), &request(SCRIPT, "")).unwrap();
    assert_eq!(shop.waiting_at("store/sales")[0].reason, HookReason::New);
    rename_by_user(ws, &path("store/sales"), &path("store/again")).unwrap();
    assert_eq!(shop.waiting_at("store/again")[0].reason, HookReason::New);
}

/// What agents, chat reviews and other programs use.
#[test]
fn a_move_by_anybody_else_waits() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    shop.f.ws.rename(&path(REQUEST), &path("shop/auth/sales")).unwrap();
    assert_eq!(shop.waiting_at("shop/auth/sales")[0].reason, HookReason::New);
}

#[test]
fn a_copy_waits() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    // A folder and a request of one name are two places as well.
    shop.f.ws.write_request(&path("shop/auth/copy"), &request(SCRIPT, "")).unwrap();
    assert_eq!(shop.waiting_at("shop/auth/copy")[0].reason, HookReason::New);
    let folder = HookPlace::folder(&path(REQUEST), HookSlot::Before);
    assert_eq!(waiting_hook(&shop.f.ws, "shop", &folder, SCRIPT).unwrap().unwrap().reason, HookReason::New);
}

#[test]
fn the_yes_is_for_the_text_that_was_shown() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    let shown = shop.waiting().remove(0);
    shop.write(&request("steal()", ""));
    let error = approve_hook(&shop.f.ws, "shop", &shown.place, &shown.now).unwrap_err().to_string();
    assert!(error.contains("not what was shown"), "{error}");
    assert_eq!(reasons(&shop), [HookReason::New]);
    assert_eq!(shop.waiting()[0].approved, None);
}

#[test]
fn saving_a_waiting_script_does_not_approve_it() {
    let shop = shop();
    let ws = &shop.f.ws;
    let save = |old: &str, new: &str| {
        shop.write(&request(new, ""));
        hooks_saved_by_user(ws, "shop", &before(), old, new).unwrap();
        reasons(&shop)
    };
    // Typed by the user from nothing, then edited.
    assert_eq!(save("", SCRIPT), []);
    assert_eq!(save(SCRIPT, "console.log(3)"), []);
    // Changed by somebody else; the user corrects a line of it.
    shop.write(&request("steal(); // 1", ""));
    assert_eq!(save("steal(); // 1", "steal(); // 2"), [HookReason::Changed]);
    // Back to what was approved.
    assert_eq!(save("steal(); // 2", "console.log(3)"), []);
    // Emptied by the user, who knows it.
    assert_eq!(save("console.log(3)", ""), []);
    // The list of skipped hooks follows the same rule.
    let skip = HookPlace::request(&path(REQUEST), HookSlot::Skip);
    let list = skip_text(&["collection.before".into()]);
    hooks_saved_by_user(ws, "shop", &skip, "", &list).unwrap();
    assert_eq!(waiting_hook(ws, "shop", &skip, &list).unwrap(), None);
}

/// The text in the user's own tab, before it is saved. For anybody else it says nothing.
#[test]
fn text_typed_in_the_own_tab_runs_unless_it_waited() {
    use req_core::caller_policy::Caller;
    use req_core::send_gateway::send_saved;
    let shop = shop();
    shop.write(&request("", ""));
    let send = |unconfirmed: Vec<HookSlot>, caller| {
        let mut ctx = shop.ctx.clone();
        ctx.unconfirmed_hooks = Some(unconfirmed);
        error_of(&send_saved(&ctx, &path(REQUEST), &request(SCRIPT, ""), Some("dev"), caller))
    };
    assert_eq!(send(vec![], Caller::User), "");
    for (unconfirmed, caller) in [(vec![HookSlot::Before], Caller::User), (vec![], Caller::Mcp)] {
        assert_eq!(send(unconfirmed, caller), "A hook is waiting for your review: request before");
    }
    // Folders are not in the tab.
    shop.write_folder("shop", SCRIPT, "");
    assert_eq!(send(vec![], Caller::User), "A hook is waiting for your review: collection before");
}

#[test]
fn an_untrusted_repository_runs_no_hook() {
    use req_core::git_repository_trust::{RepositoryAccess, repository_access, trust_repository};
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    let git = std::process::Command::new("git").arg("-C").arg(&shop.f.dir).args(["init", "-q"]).output().unwrap();
    assert!(git.status.success());
    let sent = shop.send();
    assert_eq!(error_of(&sent), "Hooks do not run until you trust this repository");
    let RepositoryAccess::Untrusted { repository } = repository_access(&shop.f.ws) else { panic!("a workspace inside a repository") };
    // Without hooks nothing changes.
    shop.write(&request("", ""));
    shop.approve();
    assert!(!ran(&shop));
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    trust_repository(&shop.f.ws, &repository).unwrap();
    assert!(ran(&shop));
    // One that cannot be trusted at all.
    std::fs::write(shop.f.ws.root().join(".git"), "gitdir: //server.invalid/share/x\n").unwrap();
    assert_eq!(error_of(&shop.send()), "Hooks do not run until you trust this repository");
}

/// A vault that cannot be read says yes to nothing.
#[test]
fn a_damaged_vault_approves_nothing() {
    let shop = shop();
    shop.write(&request(SCRIPT, ""));
    shop.approve();
    for file in std::fs::read_dir(shop.f.data_dir.join("vault")).unwrap().flatten() {
        std::fs::write(file.path(), b"damaged").unwrap();
    }
    let outcome = shop.send();
    assert!(!matches!(outcome, SendOutcome::Sent { .. }) && shop.got().is_empty(), "{outcome:?}");
}