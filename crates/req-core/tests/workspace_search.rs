//! "Search in workspace" over real request files.

use req_core::item_path::ItemPath;
use req_core::request_model::{AuthConfig, KeyValue, RequestBody, RequestDoc};
use req_core::workspace_search::{MAX_HITS, SearchField, SearchQuery, search_workspace};
use req_core::workspace_store::Workspace;
use std::time::Instant;

fn workspace(name: &str) -> Workspace {
    let dir = std::env::temp_dir().join(format!("req-search-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Workspace::open(&dir).unwrap()
}

fn query(text: &str) -> SearchQuery {
    SearchQuery { text: text.into(), ..Default::default() }
}

fn write(ws: &Workspace, path: &str, doc: &RequestDoc) {
    ws.write_request(&ItemPath::parse(path).unwrap(), doc).unwrap();
}

#[test]
fn finds_every_field_with_line_and_ranges() {
    let ws = workspace("fields");
    let doc = RequestDoc {
        method: "POST".into(),
        url: "https://a.test/needle".into(),
        params: vec![KeyValue::new("q", "needle")],
        headers: vec![KeyValue::new("X-Needle", "1")],
        body: RequestBody::Raw { content_type: "application/json".into(), text: "{\n  \"a\": \"Needle needle\"\n}".into() },
        auth: AuthConfig::Bearer { token: "needle-token".into() },
        docs: "first\nfinds the needle".into(),
        ..Default::default()
    };
    write(&ws, "shop/needle request", &doc);
    let hits = search_workspace(&ws, &query("needle")).unwrap();
    let fields: Vec<(SearchField, usize)> = hits.iter().map(|h| (h.field, h.line)).collect();
    use SearchField::{Auth, Body, Docs, Header, Name, Param, Url};
    assert_eq!(fields, [(Name, 1), (Url, 1), (Param, 1), (Header, 1), (Auth, 1), (Body, 2), (Docs, 2)]);
    let body = &hits[5];
    assert_eq!(body.method, "POST");
    assert_eq!(body.ranges.iter().map(|r| &body.snippet[r.clone()]).collect::<Vec<_>>(), ["Needle", "needle"]);
}

#[test]
fn options_and_regex_errors() {
    let ws = workspace("options");
    write(&ws, "c/a", &RequestDoc { url: "http://a.test/Users/user_id/user".into(), ..Default::default() });
    let count = |q: SearchQuery| search_workspace(&ws, &q).unwrap().first().map_or(0, |h| h.ranges.len());
    assert_eq!(count(query("user")), 3);
    assert_eq!(count(SearchQuery { match_case: true, ..query("user") }), 2);
    assert_eq!(count(SearchQuery { whole_word: true, ..query("user") }), 1);
    assert_eq!(count(SearchQuery { regex: true, ..query("us.r(s|_id)") }), 2);
    assert_eq!(count(query("us.r")), 0);
    let error = search_workspace(&ws, &SearchQuery { regex: true, ..query("(open") }).unwrap_err().to_string();
    assert!(error.starts_with("Invalid regular expression: unclosed group"), "{error}");
    assert!(search_workspace(&ws, &query("")).unwrap().is_empty());
}

#[test]
fn environments_are_not_searched() {
    let ws = workspace("env");
    write(&ws, "c/a", &RequestDoc { url: "{{token}}".into(), ..Default::default() });
    // Environment files live in `<collection>/environments`; written by hand so no vault is touched.
    let folder = ws.root().join("c").join("environments");
    std::fs::create_dir_all(&folder).unwrap();
    let file = r#"{"name":"prod","variables":[{"key":"token","value":"s3cr3t-value","secret":false,"enabled":true}]}"#;
    std::fs::write(folder.join("prod.env.json"), file).unwrap();
    assert!(search_workspace(&ws, &query("s3cr3t")).unwrap().is_empty());
}

#[test]
fn big_body_is_cut_to_a_snippet_and_hits_are_capped() {
    let ws = workspace("big");
    let line = format!("{}needle{}", "x".repeat(200_000), "y".repeat(200_000));
    let text = format!("{line}\n{}", "needle\n".repeat(2_000));
    write(&ws, "c/big", &RequestDoc { body: RequestBody::Raw { content_type: "text/plain".into(), text }, ..Default::default() });
    let started = Instant::now();
    let hits = search_workspace(&ws, &query("needle")).unwrap();
    println!("workspace search, 400 KB line + 2000 lines: {:?}", started.elapsed());
    assert_eq!(hits.len(), MAX_HITS);
    assert!(hits[0].snippet.len() < 200);
    assert_eq!(&hits[0].snippet[hits[0].ranges[0].clone()], "needle");
}

/// The UI hands the ranges to the text renderer, which needs them on char boundaries of the snippet.
#[test]
fn ranges_stay_inside_a_snippet_whose_end_was_trimmed() {
    let ws = workspace("trimmed");
    let cut = format!("needle{}tail", " ".repeat(300));
    for (at, docs) in ["needle   ", "    ", cut.as_str(), "\u{1ea5} "].into_iter().enumerate() {
        write(&ws, &format!("shop/r{at}"), &RequestDoc { docs: docs.into(), ..Default::default() });
    }
    for text in [r"\s+", r"needle\s+", r"\S+\s"] {
        let hits = search_workspace(&ws, &SearchQuery { regex: true, ..query(text) }).unwrap();
        assert!(!hits.is_empty(), "{text}");
        for hit in hits {
            for range in &hit.ranges {
                assert!(!range.is_empty() && hit.snippet.get(range.clone()).is_some(), "{text}: {range:?} of {:?}", hit.snippet);
            }
        }
    }
}

#[test]
fn two_thousand_files() {
    let ws = workspace("many");
    for i in 0..2_000 {
        write(&ws, &format!("c{}/request {i}", i % 10), &RequestDoc { url: format!("https://api.example.com/items/{i}"), ..Default::default() });
    }
    let started = Instant::now();
    let hits = search_workspace(&ws, &query("items/199")).unwrap();
    println!("workspace search over 2000 files: {:?}, {} hits", started.elapsed(), hits.len());
    assert_eq!(hits.len(), 11);
    let started = Instant::now();
    let index = req_core::request_search_index::RequestIndex::build(&ws).unwrap();
    println!("index build over 2000 files: {:?}", started.elapsed());
    assert_eq!(index.entries.len(), 2_000);
    let _ = std::fs::remove_dir_all(ws.root());
}
