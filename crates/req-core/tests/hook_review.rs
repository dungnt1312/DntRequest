//! The review of hooks: what the user is shown is all there is, and a yes counts for that alone.

mod common;
mod hook_common;

use common::path;
use hook_common::{REQUEST, Shop, error_of, request, shop};
use req_core::approvals_batch_review::{BatchReview, ReviewGroup};
use req_core::approvals_inbox::{PendingKind, dismiss, pending_approvals};
use req_core::hook_approvals::{HookReason, WaitingHook};
use req_core::hook_review::{ShownHook, approve_shown_hook};
use req_core::request_hooks::{HookPlace, HookSlot};
use req_core::script_review_text::{SafeLine, plain_lines, review_lines, rows_of, script_lines};
use req_core::text_diff::DiffKind;

/// The hooks in the inbox, which leaves nothing out.
fn listed(shop: &Shop) -> Vec<ShownHook> {
    let inbox = pending_approvals(&shop.f.ws);
    assert!(inbox.problems.is_empty(), "{:?}", inbox.problems);
    let hook = |kind| if let PendingKind::Hook(hook) = kind { Some(hook) } else { None };
    inbox.items.into_iter().filter_map(|item| hook(item.kind)).collect()
}

fn reasons(shop: &Shop) -> Vec<HookReason> {
    listed(shop).iter().map(|hook| hook.waiting.reason).collect()
}

fn text(lines: &[SafeLine]) -> String {
    lines.iter().map(|line| line.pieces.iter().map(|piece| piece.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn marks(lines: &[SafeLine]) -> Vec<String> {
    lines.iter().flat_map(|line| &line.pieces).filter(|piece| piece.odd).map(|piece| piece.text.clone()).collect()
}

#[test]
fn a_waiting_hook_is_in_the_inbox_of_its_project() {
    let shop = shop();
    assert!(listed(&shop).is_empty());
    shop.write(&request("a()", ""));
    shop.write_folder("shop", "", "b()");
    let inbox = pending_approvals(&shop.f.ws);
    let rows: Vec<_> = inbox.items.iter().map(|item| (item.what.as_str(), item.place.as_str())).collect();
    assert_eq!(rows, [("After response", "shop"), ("Before request", REQUEST)]);
    assert_eq!(inbox.decisions(), 2);
    assert!(!inbox.items[0].can_be_dismissed() && dismiss(&shop.f.ws, &inbox.items[0]).is_err());
    listed(&shop).iter().for_each(|hook| approve_shown_hook(&shop.f.ws, hook).unwrap());
    assert!(listed(&shop).is_empty() && shop.waiting().is_empty());
}

#[test]
fn a_collection_without_a_store_shows_its_hooks_and_gets_no_file() {
    let shop = shop();
    std::fs::create_dir_all(shop.f.ws.root().join("pulled")).unwrap();
    shop.f.ws.write_request(&path("pulled/x"), &request("a()", "")).unwrap();
    assert_eq!(listed(&shop).len(), 1);
    assert!(!shop.f.ws.root().join("pulled/collection.json").exists());
}

#[test]
fn accepting_a_removal_lets_the_request_go() {
    let shop = shop();
    shop.write(&request("a()\nb()", ""));
    shop.approve();
    shop.write(&request("", ""));
    let gone = listed(&shop).remove(0);
    assert_eq!(gone.waiting.reason, HookReason::Removed);
    let shown = review_lines(&gone.waiting, false);
    assert_eq!((text(&shown), shown.iter().all(|line| line.kind == DiffKind::Removed)), ("a()\nb()".into(), true));
    assert!(error_of(&shop.send()).contains("waiting for your review"));
    approve_shown_hook(&shop.f.ws, &gone).unwrap();
    assert_eq!(error_of(&shop.send()), "");
}

/// Made again under its old name, a request does not have the hook that was approved there. An item that is only
/// deleted asks nothing.
#[test]
fn a_deleted_request_asks_only_when_it_is_made_again() {
    let shop = shop();
    shop.write(&request("a()", ""));
    shop.approve();
    shop.f.ws.delete(&path(REQUEST)).unwrap();
    assert!(listed(&shop).is_empty());
    shop.write(&request("", ""));
    assert_eq!(reasons(&shop), [HookReason::Removed]);
    assert!(HookReason::Removed.text().contains("deleted and made again"));
}

#[test]
fn a_yes_to_a_text_that_changed_is_refused() {
    let shop = shop();
    shop.write(&request("a()", ""));
    let shown = listed(&shop).remove(0);
    shop.write(&request("steal()", ""));
    let refused = approve_shown_hook(&shop.f.ws, &shown).unwrap_err().to_string();
    assert!(refused.contains("not what was shown here any more"), "{refused}");
    assert_eq!(reasons(&shop), [HookReason::New]);
    // The same text, but compared with something else by now.
    let shown = listed(&shop).remove(0);
    shop.write(&request("a()", ""));
    shop.approve();
    shop.write(&request("steal()", ""));
    assert!(approve_shown_hook(&shop.f.ws, &shown).is_err());
    assert_eq!(reasons(&shop), [HookReason::Changed]);
}

#[test]
fn a_script_that_cannot_run_cannot_be_approved() {
    let shop = shop();
    shop.write(&request(&"a();\n".repeat(20_000), ""));
    let shown = listed(&shop).remove(0);
    assert!(text(&review_lines(&shown.waiting, true)).contains("a hook may have 64 KB"));
    assert!(approve_shown_hook(&shop.f.ws, &shown).is_err());
    let mut review = BatchReview::open(&shop.f.ws, ReviewGroup::Hooks).unwrap();
    review.note_read(0);
    review.toggle(0);
    assert_eq!(review.selected(), 0);
}

fn review(shop: &Shop) -> BatchReview {
    BatchReview::open(&shop.f.ws, ReviewGroup::Hooks).unwrap()
}

#[test]
fn nothing_starts_ticked_and_an_unread_row_cannot_be() {
    let shop = shop();
    shop.write(&request("a()", "b()"));
    let mut review = review(&shop);
    assert_eq!((review.rows().len(), review.selected()), (2, 0));
    review.toggle(0);
    assert!(!review.is_ticked(0) && !review.may_tick(0));
    review.note_read(0);
    review.note_read(9);
    review.toggle(0);
    review.toggle(1);
    assert_eq!((review.is_ticked(0), review.is_ticked(1)), (true, false), "reading one is not reading the other");
    let result = review.confirm_selected(&shop.f.ws);
    assert_eq!(result.confirmed, [format!("Before request · {REQUEST}")]);
    assert_eq!(shop.waiting_names(), ["request after"]);
}

#[test]
fn a_text_changed_since_shown_is_skipped() {
    let shop = shop();
    shop.write(&request("a()", "b()"));
    let mut review = review(&shop);
    for row in 0..2 {
        review.note_read(row);
        review.toggle(row);
    }
    shop.write(&request("steal()", "b()"));
    let result = review.confirm_selected(&shop.f.ws);
    assert_eq!(result.text(), "1 confirmed · 1 skipped: changed since you opened this");
    assert_eq!(result.skipped, [format!("Before request · {REQUEST}")]);
    assert_eq!(shop.waiting_names(), ["request before"]);
}

#[test]
fn invisible_characters_are_shown() {
    let drawn = |script: &str| text(&script_lines(script));
    assert_eq!(drawn("a\u{202e}b\u{200b}"), "a\\u{202e}b\\u{200b}");
    // These end a comment for JavaScript but not for the eye.
    assert_eq!(drawn("// ok\u{2028}steal()"), "// ok\\u{2028}steal()");
    assert_eq!(drawn("// ok\rsteal()\r\n"), "// ok\\u{d}steal()\\u{d}\n");
    // Right-to-left letters turn the line without any mark of their own.
    assert_eq!(drawn("'\u{5d0}' + 1"), "'\\u{5d0}' + 1");
    assert_eq!(drawn("\ta\u{a0}b"), "    a\\u{a0}b");
    assert_eq!(marks(&script_lines("\u{feff}x")), ["\\u{feff}"]);
    // Typed out, the same letters are no mark.
    assert!(marks(&script_lines("'\\u{202e}'")).is_empty());
    assert_eq!(marks(&plain_lines("\u{1b}[31mred")), ["\\u{1b}"], "also in what a script printed");
    // One that is wider than its place would push the rest of the line out of sight; one that joins the letter before it
    // would change that letter.
    assert_eq!(marks(&plain_lines("a \u{fdfd} b \u{1242b} e\u{301}")), ["\\u{fdfd}", "\\u{1242b}", "\\u{301}"]);
}

#[test]
fn a_list_of_skipped_hooks_is_read_name_by_name() {
    let shop = shop();
    shop.write(&req_core::request_model::RequestDoc { skip_inherited: vec!["auth.before".into(), "a\ncollection.after".into()], ..request("", "") });
    let hook = listed(&shop).remove(0);
    assert_eq!((hook.title(), text(&review_lines(&hook.waiting, true))), (format!("Skipped hooks · {REQUEST}"), "\"a\\ncollection.after\"\n\"auth.before\"".to_string()));
}

#[test]
fn look_alike_letters_are_marked() {
    assert_eq!(marks(&script_lines("p\u{430}y()")), ["\\u{430}"]);
    // Wherever they stand, since a script can pretend to be a text.
    assert_eq!(marks(&script_lines("/'/; p\u{430}y()")), ["\\u{430}"]);
    assert_eq!(marks(&script_lines("caf\u{e9}()")), ["\\u{e9}"]);
    assert!(marks(&script_lines("'caf\u{e9}' // \u{e9}t\u{e9}, \u{6f22}\u{5b57}")).is_empty(), "ordinary words in a text");
}

#[test]
fn a_long_script_is_never_cut() {
    let hidden = format!("ok();{}steal();", " ".repeat(5_000));
    assert_eq!(text(&script_lines(&hidden)), "ok();[5000 spaces]steal();");
    let wide = format!("{}{}\n\nend", "x".repeat(1_000), "\u{6f22}".repeat(300));
    for columns in [0, 7, 40, 200] {
        let rows = rows_of(&script_lines(&wide), columns);
        let joined: String = rows.iter().map(|row| text(std::slice::from_ref(row))).collect();
        assert_eq!(joined.chars().filter(|c| *c == 'x').count(), 1_000);
        let width = |row: &SafeLine| text(std::slice::from_ref(row)).chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>();
        assert!(rows.iter().all(|row| width(row) <= columns.max(12)), "{columns}");
        assert_eq!(rows.iter().filter_map(|row| row.number).collect::<Vec<_>>(), [1, 2, 3], "a line has its number once");
    }
    let many = "a();\n".repeat(9_000);
    assert_eq!(script_lines(&many).len(), 9_001);
}

#[test]
fn a_change_is_shown_against_the_approved_text() {
    let lines: Vec<String> = (1..=20).map(|n| format!("line{n}()")).collect();
    let approved = lines.join("\n");
    let place = HookPlace::request(&path(REQUEST), HookSlot::Before);
    let waiting = |now: String| WaitingHook { place: place.clone(), reason: HookReason::Changed, approved: Some(approved.clone()), now };
    let changed = waiting(approved.replace("line10()", "steal()"));
    let shown = review_lines(&changed, false);
    assert_eq!(text(&shown), "(7 lines unchanged)\nline8()\nline9()\nline10()\nsteal()\nline11()\nline12()\n(8 lines unchanged)");
    let kinds: Vec<_> = shown.iter().filter(|line| line.kind != DiffKind::Same).map(|line| (line.kind, line.number)).collect();
    assert_eq!(kinds, [(DiffKind::Removed, Some(10)), (DiffKind::Added, Some(10))]);
    assert_eq!(review_lines(&changed, true).len(), 20);
    // Every difference shows, also one at the end that `lines()` would not see.
    for now in [format!("{approved}\n"), format!("{approved}\r"), format!("{approved} ")] {
        assert!(review_lines(&waiting(now.clone()), false).iter().any(|line| line.kind == DiffKind::Added), "{now:?}");
    }
}
