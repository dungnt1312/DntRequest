//! The JSONPath subset: every supported form, syntax errors and speed on large documents.

use req_core::json_path_filter::parse;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn doc() -> Value {
    json!({"data": [{"id": 1, "tag": {"id": "a"}}, {"id": 2}, {"id": 3}], "odd key": {"it's": true}, "total": 3})
}

fn select(path: &str) -> Vec<Value> {
    parse(path).unwrap().select(&doc()).into_iter().cloned().collect()
}

#[test]
fn every_form_selects() {
    assert_eq!(select("$"), [doc()]);
    assert_eq!(select("$.total"), [json!(3)]);
    assert_eq!(select("$['odd key'][\"it's\"]"), [json!(true)]);
    assert_eq!(select("$['odd key']['it\\'s']"), [json!(true)]);
    assert_eq!(select("$.data[0].id"), [json!(1)]);
    assert_eq!(select("$.data[-1].id"), [json!(3)]);
    assert_eq!(select("$.data[*].id"), [json!(1), json!(2), json!(3)]);
    assert_eq!(select("$.data.*.id"), [json!(1), json!(2), json!(3)]);
    assert_eq!(select("$..id"), [json!(1), json!("a"), json!(2), json!(3)]);
    assert_eq!(select("$..[0].id"), [json!(1)]);
    assert_eq!(select("$.data..*").len(), 8);
    assert_eq!(select("$.data[1:].id"), [json!(2), json!(3)]);
    assert_eq!(select("$.data[:2].id"), [json!(1), json!(2)]);
    assert_eq!(select("$.data[-2:-1].id"), [json!(2)]);
    assert_eq!(select("$.data[ : ].id").len(), 3);
    assert_eq!(select(" $.data[0:99].id ").len(), 3);
}

#[test]
fn what_does_not_exist_selects_nothing() {
    for path in ["$.nope", "$.data[3]", "$.data[-4]", "$.data[2:1]", "$.total.x", "$.total[0]", "$.data.id"] {
        assert!(select(path).is_empty(), "{path}");
    }
}

#[test]
fn repeated_descent_reports_each_node_once() {
    assert_eq!(select("$..data..id"), select("$..id"));
}

#[test]
fn paths_are_normalized_and_parse_back() {
    let body = doc();
    let found = parse("$..*").unwrap().select_with_paths(&body);
    let paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
    for expected in ["$.data", "$.data[0].tag.id", "$['odd key']", "$['odd key']['it\\'s']"] {
        assert!(paths.contains(&expected), "{expected} in {paths:?}");
    }
    for (path, value) in &found {
        assert_eq!(parse(path).unwrap().select(&body), [*value], "{path}");
    }
    assert_eq!(parse("$['data'][-1]").unwrap().select_with_paths(&body)[0].0, "$.data[2]");
}

#[test]
fn invalid_paths_name_the_position() {
    for (path, position) in [
        ("", 1), ("data", 1), ("$x", 2), ("$.", 3), ("$..", 4), ("$.a..", 6), ("$[", 3), ("$[]", 3), ("$[1", 4), ("$['a", 5),
        ("$['a'", 6), ("$['a\\", 6), ("$[a]", 3), ("$[1:2:3]", 6), ("$[-]", 3), ("$[99999999999999999999]", 3), ("$.a b", 4), ("$[?(@.a)]", 3),
    ] {
        let error = parse(path).expect_err(path).to_string();
        assert!(error.contains(&format!("at position {position}:")), "{path:?}: {error}");
    }
}

#[test]
fn recursive_descent_is_fast_on_a_megabyte() {
    let rows: Vec<Value> = (0..16_000).map(|i| json!({"id": i, "name": "some product name", "nested": {"a": {"b": [i, i]}}})).collect();
    let body = json!({"rows": rows});
    assert!(body.to_string().len() > 1_000_000);
    let started = Instant::now();
    assert_eq!(parse("$..b[0]").unwrap().select(&body).len(), 16_000);
    assert_eq!(parse("$..id").unwrap().select_with_paths(&body).len(), 16_000);
    assert!(!parse("$..*..*..*").unwrap().select(&body).is_empty());
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());

    let mut deep = json!({"leaf": 1});
    for _ in 0..500 {
        // Moved in: `json!` would re-serialize the whole value recursively on every level.
        deep = Value::Object([("next".to_string(), deep)].into_iter().collect());
    }
    assert_eq!(parse("$..leaf").unwrap().select(&deep), [&json!(1)]);
}
