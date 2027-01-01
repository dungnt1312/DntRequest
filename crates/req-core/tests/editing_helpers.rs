//! Bulk edit / paste parsing, JSON body checks, the URL preview, drafts and variable positions.

use req_core::draft_store::{Draft, DraftStore};
use req_core::editor_panel_id::EditorPanelId;
use req_core::json_body_text::{check_json, format_json};
use req_core::key_value_text::{format_bulk, keep_descriptions, parse_bulk, parse_pasted};
use req_core::request_model::{AuthConfig, KeyValue, RequestDoc};
use req_core::resolved_url_preview::preview_url;
use req_core::url_query_codec::split_url_query;
use req_core::variable_substitution::{VarMap, tokens};

fn off(key: &str, value: &str) -> KeyValue {
    KeyValue { enabled: false, ..KeyValue::new(key, value) }
}

#[test]
fn bulk_text_round_trips_with_disabled_rows() {
    let rows = vec![KeyValue::new("Accept", "application/json"), off("X-Trace", "a: b"), KeyValue::new(":path", "/x"), KeyValue::new("empty", "")];
    let text = format_bulk(&rows);
    assert_eq!(text, "Accept: application/json\n# X-Trace: a: b\n:path: /x\nempty: ");
    assert_eq!(parse_bulk(&text), rows);
    assert_eq!(parse_bulk("\n  #  \nflag\n"), [KeyValue::new("flag", "")]);
}

#[test]
fn descriptions_follow_their_key_through_bulk_edit() {
    let noted = |k: &str, d: &str| KeyValue { description: d.into(), ..KeyValue::new(k, "") };
    let old = [noted("a", "first"), noted("a", "second"), noted("b", "bee")];
    let mut new = parse_bulk("b: 1\na: 2\na: 3\nc: 4");
    keep_descriptions(&old, &mut new);
    assert_eq!(new.iter().map(|r| r.description.as_str()).collect::<Vec<_>>(), ["bee", "first", "second", ""]);
}

#[test]
fn pasted_blocks_become_rows_and_plain_values_do_not() {
    assert_eq!(parse_pasted("a=1&b=x%20y").unwrap(), [KeyValue::new("a", "1"), KeyValue::new("b", "x y")]);
    assert_eq!(parse_pasted("Accept: */*\r\nHost: a.test:80\r\n").unwrap(), [KeyValue::new("Accept", "*/*"), KeyValue::new("Host", "a.test:80")]);
    assert_eq!(parse_pasted("name\tAda\nrole\tadmin").unwrap(), [KeyValue::new("name", "Ada"), KeyValue::new("role", "admin")]);
    assert_eq!(parse_pasted("a=1\nb=2").unwrap().len(), 2);
    for value in ["Bearer abc", "https://a.test/x?a=1&b=2", "application/json", "a: b", "two words\nmore words"] {
        assert_eq!(parse_pasted(value), None, "{value}");
    }
}

#[test]
fn variable_positions_survive_unicode_and_stray_braces() {
    let text = "→{{ a }}/{{b}} }} {{ {{c}}";
    let found: Vec<(&str, &str)> = tokens(text).into_iter().map(|(range, name)| (&text[range], name)).collect();
    assert_eq!(found, [("{{ a }}", "a"), ("{{b}}", "b"), ("{{c}}", "c")]);
    assert!(tokens(&"}}".repeat(200_000)).is_empty());
}

#[test]
fn json_with_variables_is_checked_and_formatted_in_place() {
    let text = r#"{"b":{{id}},"a":[],"s":"x,{y} {{v}}","n":1.50}"#;
    assert_eq!(check_json(text), Ok(()));
    assert_eq!(format_json(text).unwrap(), "{\n  \"b\": {{id}},\n  \"a\": [],\n  \"s\": \"x,{y} {{v}}\",\n  \"n\": 1.50\n}");
    let problem = check_json("{\n  \"a\": {{x}},\n  oops\n}").unwrap_err();
    assert_eq!((problem.line, problem.column), (3, 3));
    assert_eq!(check_json("   "), Ok(()));
}

#[test]
fn preview_encodes_params_and_never_fills_unlisted_variables() {
    let doc = RequestDoc {
        url: "{{base}}/users?q=a%20b".into(),
        params: vec![KeyValue::new("page", "{{page}}"), off("skip", "1"), KeyValue::new("k", "x&y {{token}}")],
        auth: AuthConfig::ApiKey { key: "api_key".into(), value: "{{token}}".into(), in_query: true },
        ..RequestDoc::default()
    };
    // `token` is a secret: the caller leaves it out, so it stays a name.
    let public = VarMap::from([("base".to_string(), "https://a.test".to_string()), ("page".to_string(), "2".to_string())]);
    assert_eq!(preview_url(&doc, &public), "https://a.test/users?page=2&k=x%26y%20{{token}}&q=a%20b&api_key={{token}}");
    assert_eq!(preview_url(&RequestDoc { url: "a.test".into(), ..RequestDoc::default() }, &public), "http://a.test");
}

#[test]
fn a_typed_query_survives_the_round_trip_through_params() {
    let (base, params) = split_url_query("https://a.test/s?q=a%26b+c&x={{v}}&flag");
    let doc = RequestDoc { url: base, params, ..RequestDoc::default() };
    assert_eq!(preview_url(&doc, &VarMap::new()), "https://a.test/s?q=a%26b%20c&x={{v}}&flag=");
}

#[test]
fn drafts_are_kept_per_workspace_and_removed_when_empty() {
    let dir = std::env::temp_dir().join(format!("req-drafts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    const PANEL: EditorPanelId = EditorPanelId(1);
    let store = DraftStore::new(&dir, &dir.join("ws-a"));
    let draft = Draft { panel: Some(PANEL), path: Some("c/r".into()), doc: RequestDoc { url: "{{base}}".into(), ..Default::default() }, base: Some(Default::default()), index: 2, active: true };
    store.save_panel(PANEL, std::slice::from_ref(&draft)).unwrap();
    assert_eq!(store.claim(PANEL, &[PANEL]).unwrap().drafts, [draft]);
    assert!(DraftStore::new(&dir, &dir.join("ws-b")).claim(PANEL, &[PANEL]).unwrap().drafts.is_empty());
    store.save_panel(PANEL, &[]).unwrap();
    store.save_panel(PANEL, &[]).unwrap();
    assert!(store.claim(PANEL, &[PANEL]).unwrap().drafts.is_empty());

    let folder = dir.join("drafts");
    store.save_panel(PANEL, &[Draft { panel: None, path: None, doc: Default::default(), base: None, index: 0, active: false }]).unwrap();
    let file = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path();
    std::fs::write(&file, b"{broken").unwrap();
    assert!(store.claim(PANEL, &[PANEL]).is_err());
    assert!(file.with_extension("bad").exists() && !file.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
