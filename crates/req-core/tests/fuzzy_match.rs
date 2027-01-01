//! Ranking, highlight positions and speed of the quick-open matcher and index.

use req_core::fuzzy_match::fuzzy_text;
use req_core::item_path::ItemPath;
use req_core::request_search_index::{IndexedRequest, RequestIndex};
use std::time::Instant;

fn score(query: &str, text: &str) -> i32 {
    fuzzy_text(query, text).unwrap().0
}

fn index(entries: &[(&str, &str, &str)]) -> RequestIndex {
    RequestIndex { entries: entries.iter().map(|(p, m, u)| IndexedRequest::new(ItemPath::parse(p).unwrap(), *m, *u)).collect() }
}

fn names<'a>(index: &'a RequestIndex, query: &str, method: Option<&str>, recent: &[&str]) -> Vec<&'a str> {
    let recent: Vec<String> = recent.iter().map(|r| r.to_string()).collect();
    index.search(query, method, &recent, 50).iter().map(|h| index.entries[h.entry].name()).collect()
}

#[test]
fn ranks_exact_prefix_word_start_inside_scattered() {
    let order = ["user", "user list", "get user", "superuser", "u-s-x-e-r"];
    for pair in order.windows(2) {
        assert!(score("user", pair[0]) > score("user", pair[1]), "{pair:?}");
    }
    assert!(fuzzy_text("user", "resu").is_none());
    assert!(score("gu", "getUser") > score("gu", "gxxxxu"), "word starts and camel case count");
}

#[test]
fn highlights_are_byte_ranges_of_the_matched_letters() {
    assert_eq!(fuzzy_text("user", "get user").unwrap().1, vec![4..8]);
    assert_eq!(fuzzy_text("gu", "get user").unwrap().1, vec![0..1, 4..5]);
    assert_eq!(fuzzy_text("get user", "get user").unwrap().1, vec![0..3, 4..8]);
}

#[test]
fn accents_and_case_do_not_matter() {
    // "Dang nhap" (log in) with its Vietnamese diacritics.
    let text = "\u{110}\u{103}ng nh\u{1ead}p";
    let (_, ranges) = fuzzy_text("DANG nhap", text).unwrap();
    let marked: Vec<&str> = ranges.iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(marked, ["\u{110}\u{103}ng", "nh\u{1ead}p"]);
    assert!(fuzzy_text("\u{111}\u{103}ng", "dang").is_some());
    assert!(fuzzy_text("\u{65e5}\u{672c}", "api \u{65e5}\u{672c}").is_some());
}

#[test]
fn searches_name_path_method_and_url() {
    let index = index(&[
        ("shop/users/Get user", "GET", "{{base}}/users/1"),
        ("shop/users/Create user", "POST", "{{base}}/users"),
        ("shop/Health", "GET", "{{base}}/ping"),
    ]);
    assert_eq!(names(&index, "heal", None, &[]), ["Health"]);
    assert_eq!(names(&index, "ping", None, &[]), ["Health"]);
    assert_eq!(names(&index, "post user", None, &[]), ["Create user"]);
    assert_eq!(names(&index, "users", Some("po"), &[]), ["Create user"]);
    assert_eq!(names(&index, "", None, &["shop/Health"]), ["Health", "Get user", "Create user"]);
    let hit = &index.search("shop get", None, &[], 5)[0];
    let entry = &index.entries[hit.entry];
    assert_eq!((entry.folder(), entry.name()), ("shop/users", "Get user"));
    assert_eq!((hit.folder.clone(), hit.name.clone()), (vec![0..4], vec![0..3]));
    assert!(names(&index, "zzz", None, &[]).is_empty());
}

#[test]
fn two_thousand_entries_stay_fast() {
    let entries = (0..2_000).map(|i| {
        let path = ItemPath::parse(&format!("collection {}/folder {}/Get customer order {i}", i % 7, i % 40)).unwrap();
        IndexedRequest::new(path, "GET", format!("https://api.example.com/v1/customers/{i}/orders?page=1"))
    });
    let index = RequestIndex { entries: entries.collect() };
    for query in ["", "o", "order", "gtcsord", "get order 19", "nothing at all"] {
        let started = Instant::now();
        let hits = index.search(query, None, &[], 100);
        println!("quick open over 2000 entries, query {query:?}: {:?}, {} shown", started.elapsed(), hits.len());
        assert!(started.elapsed().as_millis() < 500);
    }
}
