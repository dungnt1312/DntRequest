//! Files made to eat memory or fill the disk: refused quickly, and nothing is left behind.

mod common;

use common::Fixture;
use req_core::import_file::{ImportFile, import_foreign, recognise};
use req_core::openapi_import::plan_import;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// What reading `text` as a file called `name` says, and that it did not take long.
fn outcome(fixture: &Fixture, name: &str, text: &str) -> Result<ImportFile, String> {
    let file = fixture.dir.join(name);
    std::fs::write(&file, text).unwrap();
    let started = Instant::now();
    let found = recognise(&file).map_err(|error| format!("{error:#}"));
    assert!(started.elapsed() < Duration::from_secs(20), "{name}: {:?}", started.elapsed());
    found
}

#[test]
fn a_yaml_file_whose_anchors_multiply_is_refused() {
    let fixture = Fixture::new();
    let mut lines = vec!["openapi: 3.0.0".to_string(), "a0: &a0 [x, x, x, x, x, x, x, x, x, x]".to_string()];
    lines.extend((1..12).map(|i| format!("a{i}: &a{i} [{}]", vec![format!("*a{}", i - 1); 10].join(", "))));
    // Enough real lines that the YAML library itself would go on for a long time.
    lines.extend((0..20_000).map(|i| format!("k{i}: v")));
    lines.push("paths: {}".into());
    let error = outcome(&fixture, "bomb.yaml", &lines.join("\n")).err().unwrap();
    assert!(error.contains("more values than an import may have"), "{error}");
    // The same with one long text.
    let text = format!("openapi: 3.0.0\nlong: &l {}\nall: [{}]\npaths: {{}}", "y".repeat(1024 * 1024), vec!["*l"; 100].join(", "));
    assert!(outcome(&fixture, "text.yaml", &text).err().unwrap().contains("more values"));
}

#[test]
fn json_with_too_many_or_too_deep_values_is_refused() {
    let fixture = Fixture::new();
    let wide = format!("{{\"openapi\": \"3.0.0\", \"paths\": {{}}, \"x\": [{}0]}}", "0,".repeat(3_100_000));
    assert!(outcome(&fixture, "wide.json", &wide).err().unwrap().contains("more values"));
    let deep = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
    assert!(outcome(&fixture, "deep.json", &deep).is_err());
    assert!(outcome(&fixture, "deep.yaml", &format!("a: {deep}")).err().unwrap().contains("nested too deeply"));
    // The same without brackets.
    assert!(outcome(&fixture, "dashes.yaml", &"- ".repeat(200_000)).is_err());
    let steps: String = (0..3_000).map(|i| format!("{}a:\n", " ".repeat(i))).collect();
    assert!(outcome(&fixture, "steps.yaml", &steps).is_err());
}

/// Each operation would get its own copy of the example.
#[test]
fn one_large_example_is_not_copied_into_every_request() {
    let fixture = Fixture::new();
    let example: Vec<Value> = (0..20_000).map(|i| json!(format!("value {i}"))).collect();
    let operation = json!({"post": {"requestBody": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Big"}}}}, "responses": {}}});
    let paths: serde_json::Map<String, Value> = (0..3000).map(|i| (format!("/p{i}"), operation.clone())).collect();
    let spec = json!({"openapi": "3.0.0", "info": {"title": "Big"}, "paths": paths, "components": {"schemas": {"Big": {"type": "array", "example": example}}}});
    let Ok(ImportFile::OpenApi(file)) = outcome(&fixture, "examples.json", &spec.to_string()) else { panic!("an API description") };
    let started = Instant::now();
    let plan = plan_import(&fixture.ws, &file, None).unwrap();
    assert!(plan.changes.len() >= 3000 && started.elapsed() < Duration::from_secs(60), "{:?}", started.elapsed());
}

#[test]
fn an_import_makes_a_limited_number_of_files() {
    let fixture = Fixture::new();
    let requests: Vec<Value> = (0..20_001).map(|i| json!({"name": format!("r{i}"), "request": {"method": "GET", "url": "https://a.test"}})).collect();
    let postman = json!({"info": {"name": "Many", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"}, "item": requests});
    let entries: Vec<Value> = (0..20_001).map(|i| json!({"request": {"method": "GET", "url": format!("https://a.test/{i}"), "headers": []}})).collect();
    let har = json!({"log": {"version": "1.2", "creator": {"name": "x"}, "entries": entries}});
    for (name, text) in [("many.json", postman.to_string()), ("many.har", har.to_string())] {
        let Ok(ImportFile::Collection(foreign)) = outcome(&fixture, name, &text) else { panic!("{name}") };
        let error = import_foreign(&fixture.ws, foreign).err().unwrap().to_string();
        assert!(error.contains("at most 20000"), "{name}: {error}");
    }
    assert_eq!(fixture.ws.tree().unwrap().len(), 1, "only `shop`");
}
