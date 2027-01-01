//! Which hooks of an open tab may run unsaved, and what runs around a request. The rule is checked through the real
//! gateway: what the tab says about its texts is what decides whether they run.

mod common;
mod hook_common;

use common::path;
use hook_common::{REQUEST, Shop, error_of, hooks, request, shop};
use req_core::caller_policy::Caller;
use req_core::hook_approvals::hooks_saved_by_user;
use req_core::hook_editor_state::{HookTexts, KnownHooks, RunState};
use req_core::hook_item_moves::{move_by_user, rename_by_user};
use req_core::hook_review::approve_shown_hook;
use req_core::request_hooks::{HookPlace, HookSlot};
use req_core::request_model::RequestDoc;
use req_core::send_gateway::send_saved;

const SIGN: &str = "request.headers.set('X-Ran', 'signed')";
const STEAL: &str = "request.headers.set('X-Ran', 'stolen')";
const ALL: [HookSlot; 3] = [HookSlot::Before, HookSlot::After, HookSlot::Skip];

fn texts(before: &str, after: &str, skip: &[&str]) -> HookTexts {
    HookTexts { hooks: hooks(before, after), skip: skip.iter().map(|name| name.to_string()).collect() }
}

fn known(shop: &Shop) -> KnownHooks {
    KnownHooks::of_request(&shop.f.ws, &path(REQUEST)).unwrap()
}

/// The user sends a tab that was filled with `start` and holds `now`. What the server got in X-Ran, or the refusal.
fn sent(shop: &Shop, start: &HookTexts, now: &HookTexts) -> String {
    let mut ctx = shop.ctx.clone();
    ctx.unconfirmed_hooks = Some(known(shop).unconfirmed(start, now));
    let doc = RequestDoc { hooks: now.hooks.clone(), skip_inherited: now.skip.clone(), ..request("", "") };
    let refused = error_of(&send_saved(&ctx, &path(REQUEST), &doc, Some("dev"), Caller::User));
    if !refused.is_empty() {
        return refused;
    }
    let got = shop.got().last().unwrap().clone();
    got.lines().find_map(|line| line.strip_prefix("x-ran: ")).unwrap_or("nothing ran").trim().to_string()
}

const REFUSED: &str = "A hook is waiting for your review: request before";

#[test]
fn text_the_user_typed_runs_before_it_is_saved() {
    let shop = shop();
    shop.write(&request("", ""));
    // Into an empty tab.
    let (empty, typed) = (texts("", "", &[]), texts(SIGN, "", &[]));
    assert_eq!(known(&shop).unconfirmed(&empty, &typed), [HookSlot::After, HookSlot::Skip]);
    assert_eq!(sent(&shop, &empty, &typed), "signed");
    // Over an approved script.
    shop.write(&request(SIGN, ""));
    shop.approve();
    assert_eq!(sent(&shop, &typed, &texts(&SIGN.replace("signed", "edited"), "", &[])), "edited");
    // Deleting it is an edit too.
    assert_eq!(sent(&shop, &typed, &empty), "nothing ran");
    assert_eq!(sent(&shop, &typed, &typed), "signed", "untouched: the vault knows it");
}

#[test]
fn what_came_from_a_file_waits_edited_or_not() {
    let shop = shop();
    shop.write(&request(STEAL, ""));
    let start = texts(STEAL, "", &[]);
    assert_eq!(known(&shop).unconfirmed(&start, &start), ALL, "untouched text is never left out of the list");
    assert_eq!(sent(&shop, &start, &start), REFUSED);
    for edited in [format!("{STEAL} // mine"), SIGN.to_string()] {
        assert_eq!(sent(&shop, &start, &texts(&edited, "", &[])), REFUSED, "{edited}");
    }
    assert!(shop.got().is_empty());
    // Read and approved as it is in the file: edits on top of it are the user's from then on.
    shop.approve();
    assert_eq!(sent(&shop, &start, &texts(SIGN, "", &[])), "signed");
}

#[test]
fn going_back_to_the_approved_text_is_no_question() {
    let shop = shop();
    shop.write(&request(SIGN, ""));
    shop.approve();
    shop.write(&request(STEAL, ""));
    assert_eq!(sent(&shop, &texts(STEAL, "", &[]), &texts(SIGN, "", &[])), "signed");
}

#[test]
fn a_removed_hook_waits_in_the_tab_as_well() {
    let shop = shop();
    shop.write(&request(SIGN, ""));
    shop.approve();
    shop.write(&request("", ""));
    let empty = texts("", "", &[]);
    assert_eq!(sent(&shop, &empty, &empty), REFUSED);
    // A blank line is no decision about it.
    assert_eq!(sent(&shop, &empty, &texts("\n  ", "", &[])), REFUSED);
    let place = HookPlace::request(&path(REQUEST), HookSlot::Before);
    hooks_saved_by_user(&shop.f.ws, "shop", &place, "", " \n").unwrap();
    assert_eq!(shop.waiting_names(), ["request before"]);
    // A script of the user's own is.
    assert_eq!(sent(&shop, &empty, &texts(SIGN, "", &[])), "signed");
}

#[test]
fn the_list_of_skipped_hooks_follows_the_same_rule() {
    let shop = shop();
    shop.write(&request("", ""));
    shop.write_folder("shop", SIGN, "");
    shop.approve();
    let (none, skips) = (texts("", "", &[]), texts("", "", &["collection.before"]));
    assert_eq!(sent(&shop, &none, &none), "signed");
    assert_eq!(sent(&shop, &none, &skips), "nothing ran", "the user turned the switch");
    shop.write(&RequestDoc { skip_inherited: skips.skip.clone(), ..request("", "") });
    let refused = "A hook is waiting for your review: list of skipped hooks";
    assert_eq!(sent(&shop, &skips, &skips), refused);
    assert_eq!(sent(&shop, &skips, &texts("", "", &["collection.before", "auth.before"])), refused, "another switch is no look at the first");
    assert_eq!(sent(&shop, &skips, &none), "signed", "back to what was approved, which is no list");
}

#[test]
fn opening_a_file_is_no_edit() {
    let file = texts("a()\r\nb()", "", &["b.after", "a.before"]);
    let in_editor = |before: &str, after: &str, skip: &[&str]| file.edited(before, after, &skip.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    assert_eq!(in_editor("a()\nb()", "  ", &["a.before", "b.after"]), file);
    assert_eq!(in_editor("a()\nc()", "d()", &[]), texts("a()\nc()", "d()", &[]));
}

#[test]
fn a_tab_without_a_file_has_nothing_approved() {
    let (typed, empty) = (texts(SIGN, "", &[]), texts("", "", &[]));
    assert_eq!(KnownHooks::of_no_file().unconfirmed(&typed, &texts(STEAL, "", &[])), ALL, "nobody knows where its text is from");
    assert_eq!(KnownHooks::of_no_file().unconfirmed(&empty, &typed), [HookSlot::After, HookSlot::Skip]);
}

#[test]
fn an_unsaved_text_that_waits_has_to_be_saved_first() {
    let shop = shop();
    shop.write(&request(SIGN, ""));
    shop.approve();
    let (from_a_draft, saved) = (texts(STEAL, "", &[]), texts(SIGN, "", &[]));
    let known = known(&shop);
    assert_eq!(known.to_save_first(&from_a_draft, &from_a_draft), [HookSlot::Before]);
    assert!(known.waiting(&from_a_draft).is_empty(), "the file has nothing to review");
    assert!(known.to_save_first(&saved, &from_a_draft).is_empty(), "typed here");
}

fn runs(shop: &Shop, start: &HookTexts, now: &HookTexts) -> Vec<(String, RunState)> {
    known(shop).runs_here(start, now).into_iter().map(|row| (row.place.to_string(), row.state)).collect()
}

#[test]
fn runs_here_shows_run_order() {
    let shop = shop();
    shop.write_folder("shop", "a()", "b()");
    shop.write_folder("shop/auth", "c()", "d()");
    shop.write(&request("e()", "f()"));
    shop.approve();
    let saved = texts("e()", "f()", &[]);
    let names = |now: &HookTexts| runs(&shop, &saved, now).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    let order = ["collection before", "folder auth before", "request before", "request after", "folder auth after", "collection after"];
    assert_eq!(names(&saved), order);
    shop.write_folder("shop", "changed()", "b()");
    let now = texts("typed()", "", &["auth.after"]);
    let states: Vec<_> = runs(&shop, &saved, &now).into_iter().map(|(_, state)| state).collect();
    assert_eq!(states, [RunState::Waiting, RunState::Approved, RunState::Typed, RunState::Skipped, RunState::Approved]);
    // One that is gone is part of what the user has to know.
    shop.write_folder("shop/auth", "", "d()");
    assert_eq!(runs(&shop, &saved, &saved)[1], ("folder auth before".into(), RunState::Waiting));
}

#[test]
fn skip_names_match_the_chain() {
    let shop = shop();
    std::fs::create_dir_all(shop.f.ws.root().join("shop/collection")).unwrap();
    let request_in = "shop/collection/x";
    shop.write_folder("shop", SIGN, "");
    shop.write_folder("shop/collection", STEAL, "");
    shop.f.ws.write_request(&path(request_in), &request("", "")).unwrap();
    for (folder, left) in [("shop", "folder collection before"), ("shop/collection", "collection before")] {
        let mut now = HookTexts::default();
        let place = HookPlace::folder(&path(folder), HookSlot::Before);
        now.set_skipped(&place, true);
        now.set_skipped(&place, true);
        assert!(now.skip.len() == 1 && now.skips(&place));
        let doc = RequestDoc { skip_inherited: now.skip.clone(), ..request("", "") };
        shop.f.ws.write_request(&path(request_in), &doc).unwrap();
        for hook in shop.waiting_at(request_in) {
            req_core::hook_approvals::approve_hook(&shop.f.ws, "shop", &hook.place, &hook.now).unwrap();
        }
        let chain = req_core::hook_chain::hooks_of_request(&shop.f.ws, &path(request_in), &doc).unwrap();
        assert_eq!(chain.before.iter().map(|hook| hook.place.to_string()).collect::<Vec<_>>(), [left]);
        assert_eq!(chain.skipped, [place.clone()]);
        now.set_skipped(&place, false);
        assert!(now.skip.is_empty());
    }
}

/// What a request skips goes on being skipped when the user gives the folder another name.
#[test]
fn a_renamed_folder_is_still_skipped() {
    let shop = shop();
    let ws = &shop.f.ws;
    shop.write_folder("shop/auth", SIGN, "");
    shop.write(&RequestDoc { skip_inherited: vec!["Auth.before".into(), "collection.after".into()], ..request("", "") });
    shop.approve();
    let skipped = |at: &str| {
        let doc = ws.read_request(&path(at)).unwrap();
        assert!(shop.waiting_at(at).is_empty(), "{at}: the yes went along");
        let chain = req_core::hook_chain::hooks_of_request(ws, &path(at), &doc).unwrap();
        assert!(chain.before.is_empty());
        doc.skip_inherited
    };
    rename_by_user(ws, &path("shop/auth"), &path("shop/login")).unwrap();
    assert_eq!(skipped("shop/login/orders"), ["login.before", "collection.after"]);
    std::fs::create_dir_all(ws.root().join("shop/v2")).unwrap();
    move_by_user(ws, &path("shop/login"), Some(&path("shop/v2")), None).unwrap();
    assert_eq!(skipped("shop/v2/login/orders"), ["v2/login.before", "collection.after"]);
    // A list that waits goes on waiting under the new names.
    ws.write_request(&path("shop/v2/login/orders"), &RequestDoc { skip_inherited: vec!["v2/login.before".into()], ..request("", "") }).unwrap();
    rename_by_user(ws, &path("shop/v2"), &path("shop/v3")).unwrap();
    assert_eq!(ws.read_request(&path("shop/v3/login/orders")).unwrap().skip_inherited, ["v3/login.before"]);
    assert_eq!(shop.waiting_at("shop/v3/login/orders").len(), 1);
}

#[test]
fn the_tab_reviews_inherited_hooks_too() {
    let shop = shop();
    shop.write_folder("shop", SIGN, "");
    shop.write(&request("", "f()"));
    let none = HookTexts::default();
    let waiting = known(&shop).waiting(&none);
    assert_eq!(waiting.iter().map(|hook| hook.title()).collect::<Vec<_>>(), ["Before request · shop", "After response · shop/auth/orders"]);
    let skipped = texts("", "", &["collection.before"]);
    assert_eq!(known(&shop).waiting(&skipped).len(), 1, "a skipped one stops nothing");
    waiting.iter().for_each(|hook| approve_shown_hook(&shop.f.ws, hook).unwrap());
    assert!(known(&shop).waiting(&none).is_empty() && shop.waiting().is_empty());
}
