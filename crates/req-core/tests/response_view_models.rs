//! The models behind the response views: body shape, filter, tree rows, text rows, HTML and hex.

use req_core::hex_dump::{HEX_PREVIEW_BYTES, hex_row, hex_row_count};
use req_core::html_text_preview::html_to_text;
use req_core::http_request_sender::ResponseData;
use req_core::json_tree_rows::{EXPAND_ALL_LIMIT, JsonKind, JsonTree, value_text};
use req_core::response_body_analysis::{BodyShape, ImageKind, analyze_body};
use req_core::response_filter::filter_response;
use req_core::response_text_lines::TextRows;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Instant;

fn response(content_type: &str, body: &[u8]) -> ResponseData {
    ResponseData { status: 200, headers: vec![("content-type".into(), content_type.into())], body: body.to_vec(), ..Default::default() }
}

#[test]
fn body_shapes() {
    let shape = |content_type: &str, body: &[u8]| analyze_body(&response(content_type, body)).unwrap().shape;
    assert_eq!(shape("text/plain", b""), BodyShape::Empty);
    assert_eq!(shape("text/plain", b" {\"a\":1}"), BodyShape::Json);
    assert_eq!(shape("text/html", b"<p>x</p>"), BodyShape::Html);
    assert_eq!(shape("image/svg+xml", b"<svg/>"), BodyShape::Svg);
    assert_eq!(shape("image/jpeg", b"\x89PNG\r\n\x1a\n...."), BodyShape::Image(ImageKind::Png));
    assert_eq!(shape("x/y", b"RIFF0000WEBPxxxx"), BodyShape::Image(ImageKind::Webp));
    assert_eq!(shape("x/y", b"GIF89a.."), BodyShape::Image(ImageKind::Gif));
    assert_eq!(shape("x/y", &[0xff, 0xfe, 0x01]), BodyShape::Binary);
    assert_eq!(shape("x/y", b"a\0b"), BodyShape::Binary);
    assert_eq!(shape("text/plain", b"hello"), BodyShape::Text);

    let analyzed = analyze_body(&response("application/json", br#"{"z":1,"a":12345678901234567890123}"#)).unwrap();
    assert_eq!(&*analyzed.pretty, "{\n  \"z\": 1,\n  \"a\": 12345678901234567890123\n}");
}

fn sample() -> Value {
    json!({"data": [{"id": 1, "name": "Ann"}, {"id": 2, "name": "Bob"}], "odd key": null, "ok": true})
}

#[test]
fn tree_rows_paths_values_and_folding() {
    let document = sample();
    let tree = JsonTree::build([("$".to_string(), &document)]);
    let keys: Vec<String> = tree.rows.iter().map(|r| r.key()).collect();
    assert_eq!(keys, ["$", "data", "[0]", "id", "name", "[1]", "id", "name", "odd key", "ok"]);
    assert_eq!((tree.rows[1].kind, tree.rows[1].summary.as_str()), (JsonKind::Array, "[2]"));
    assert_eq!(tree.path(4), "$.data[0].name");
    assert_eq!(tree.path(8), "$['odd key']");
    assert_eq!(value_text(&document, &tree.path(7)).as_deref(), Some("Bob"));
    assert_eq!(value_text(&document, &tree.path(2)).as_deref(), Some("{\n  \"id\": 1,\n  \"name\": \"Ann\"\n}"));

    assert_eq!(tree.visible(&HashSet::new(), None), [0]);
    assert_eq!(tree.visible(&tree.expanded_to(1), None), [0, 1, 8, 9]);
    let (all, complete) = tree.expand_all();
    assert!(complete);
    assert_eq!(tree.visible(&all, None).len(), 10);

    let (keep, matches) = tree.matching("bob");
    assert_eq!(matches, 1);
    assert_eq!(tree.visible(&HashSet::new(), Some(&keep)), [0, 1, 5, 7]);
    // A matching key keeps everything under it.
    let (keep, _) = tree.matching("data");
    assert_eq!(tree.visible(&HashSet::new(), Some(&keep)).len(), 8);
}

#[test]
fn expand_all_stops_at_the_limit() {
    let document = Value::Array((0..EXPAND_ALL_LIMIT).map(|i| json!({"id": i, "n": 1})).collect());
    let tree = JsonTree::build([("$".to_string(), &document)]);
    let (expanded, complete) = tree.expand_all();
    assert!(!complete);
    assert!(tree.visible(&expanded, None).len() <= EXPAND_ALL_LIMIT + 1);
}

#[test]
fn filter_jsonpath_and_text() {
    let document = sample();
    let pretty = serde_json::to_string_pretty(&document).unwrap();
    let run = |query: &str| filter_response(query, &pretty, Some(&document));
    assert!(run("  ").unwrap().is_none());

    let found = run("$.data[*].id").unwrap().unwrap();
    assert_eq!((found.matches, found.text.as_str()), (2, "[\n  1,\n  2\n]"));
    let tree = found.tree.unwrap();
    assert_eq!((tree.path(0).as_str(), tree.path(1).as_str()), ("$.data[0].id", "$.data[1].id"));
    assert_eq!(run("$.data[1].name").unwrap().unwrap().text, "\"Bob\"");
    assert_eq!(run("$.nope").unwrap().unwrap().matches, 0);
    assert!(run("$.data[").is_err_and(|e| !e.is_empty()));
    assert!(filter_response("$.a", "text", None).is_err_and(|e| e.contains("JSON")));

    let lines = run("ann").unwrap().unwrap();
    assert_eq!((lines.matches, lines.text.trim()), (1, "\"name\": \"Ann\""));
    assert!(lines.tree.is_none());
    assert_eq!(document, sample(), "the response is untouched");
}

#[test]
fn finding_one_field_in_five_megabytes_is_fast() {
    let items: Vec<Value> = (0..60_000).map(|i| json!({"id": i, "sku": format!("SKU-{i:07}"), "name": "A thing with a name", "price": 12.5, "tags": ["a", "b"]})).collect();
    let body = serde_json::to_vec(&json!({"data": items})).unwrap();
    assert!(body.len() > 5 * 1024 * 1024, "{}", body.len());

    let started = Instant::now();
    let analyzed = analyze_body(&response("application/json", &body)).unwrap();
    let parse_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let found = filter_response("$.data[31337].sku", &analyzed.pretty, analyzed.json.as_deref()).unwrap().unwrap();
    let one_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let all = filter_response("$..sku", &analyzed.pretty, analyzed.json.as_deref()).unwrap().unwrap();
    let descent_ms = started.elapsed().as_millis();
    let started = Instant::now();
    filter_response("SKU-0031337", &analyzed.pretty, analyzed.json.as_deref()).unwrap();
    let text_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let tree = JsonTree::build([("$".to_string(), analyzed.json.as_deref().unwrap())]);
    let tree_ms = started.elapsed().as_millis();

    println!("{} bytes: parse+pretty {parse_ms} ms, one field {one_ms} ms, $..sku {descent_ms} ms, text {text_ms} ms, tree {tree_ms} ms ({} rows)", body.len(), tree.rows.len());
    assert_eq!((found.matches, found.text.as_str()), (1, "\"SKU-0031337\""));
    assert_eq!(all.matches, 60_000);
    // Parsing happens once, when the response arrives; a filter runs on the parsed value.
    let budget = if cfg!(debug_assertions) { 1_000 } else { 200 };
    assert!(one_ms < budget, "{one_ms} ms");
}

#[test]
fn text_rows_split_long_lines() {
    let rows = TextRows::new("ab\r\nλλλλλ\n\nz".into(), 2);
    let all: Vec<_> = (0..rows.len()).map(|i| rows.row(i).unwrap()).collect();
    assert_eq!(all, [(Some(1), "ab"), (Some(2), "λλ"), (None, "λλ"), (None, "λ"), (Some(3), ""), (Some(4), "z")]);
    assert!(TextRows::new("".into(), 10).is_empty());
}

#[test]
fn html_becomes_harmless_text() {
    let html = "<!DOCTYPE html><html><head><title>T &amp; U</title><style>p{color:red}</style><script>alert('<p>no</p>')</script></head>\n<body><!-- hidden --><h1>Hello</h1><p>one\n   two &lt;b&gt; &#65;&#x42; &bogus; a < b</p><img src=x onerror=alert(1)></body></html>";
    let text = html_to_text(html);
    assert_eq!(text, "T & U\n\nHello\n\none two <b> AB &bogus; a < b\n");
    assert_eq!(html_to_text("<p>x<script>never closed"), "x\n");
}

#[test]
fn html_text_may_start_with_a_character_of_several_bytes() {
    let cases = [
        ("\u{200b}hello<p>x</p>", "\u{200b}hello\nx\n"),
        ("<p>\u{1ea5}m \u{e1}p</p>", "\u{1ea5}m \u{e1}p\n"),
        ("<b>\u{65e5}\u{672c}</b>", "\u{65e5}\u{672c}\n"),
        ("<p>\u{1f600}<br>\u{1f600}</p>", "\u{1f600}\n\u{1f600}\n"),
        ("\u{1ea5}", "\u{1ea5}\n"),
        ("<\u{1ea5}", "<\u{1ea5}\n"),
        ("<p>&\u{1ea5};</p>", "&\u{1ea5};\n"),
        // Only ASCII is lowercased, so letters whose lowercase form is longer do not shift the tags.
        ("\u{130}<SCRIPT>\u{130}</SCRIPT>\u{130}", "\u{130}\u{130}\n"),
    ];
    for (html, text) in cases {
        let shown = std::panic::catch_unwind(|| html_to_text(html));
        assert_eq!(shown.ok().as_deref(), Some(text), "{html:?}");
    }
}

#[test]
fn hex_rows() {
    let body = b"\x89PNG\r\n\x1a\n0123456789";
    assert_eq!(hex_row_count(body.len()), 2);
    assert_eq!(hex_row(body, 0), "00000000  89 50 4e 47 0d 0a 1a 0a  30 31 32 33 34 35 36 37  |.PNG....01234567|");
    assert!(hex_row(body, 1).starts_with("00000010  38 39 ") && hex_row(body, 1).ends_with("|89|"));
    assert_eq!(hex_row_count(10 * HEX_PREVIEW_BYTES), HEX_PREVIEW_BYTES / 16);
}
