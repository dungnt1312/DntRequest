//! Points of a dashboard panel from a response body.

use req_core::dashboard_panel_extract::{ExtractRule, Point, extract};
use serde_json::{Value, json};

fn series(items: &str, x: &str, y: &str) -> ExtractRule {
    ExtractRule { items: Some(items.into()), x: Some(x.into()), y: Some(y.into()), value: None }
}

fn stat(value: &str) -> ExtractRule {
    ExtractRule { value: Some(value.into()), ..Default::default() }
}

fn body() -> Value {
    json!({"data": [{"day": "mon", "orders": 4, "note": "x"}, {"day": 2, "orders": " 7.5 "}], "total": "12"})
}

fn point(x: &str, y: f64) -> Point {
    Point { x: x.into(), y }
}

fn error(rule: ExtractRule, body: &Value) -> String {
    format!("{:#}", extract(&rule, body).unwrap_err())
}

#[test]
fn series_accepts_numbers_and_numeric_strings() {
    let points = extract(&series("$.data[*]", "$.day", "$.orders"), &body()).unwrap();
    assert_eq!(points, [point("mon", 4.0), point("2", 7.5)]);
}

#[test]
fn stat_is_one_point_without_label() {
    assert_eq!(extract(&stat("$.total"), &body()).unwrap(), [point("", 12.0)]);
}

#[test]
fn no_match_names_the_path() {
    assert!(error(series("$.rows[*]", "$.day", "$.orders"), &body()).contains("items path `$.rows[*]` matched nothing"));
    assert!(error(series("$.data[*]", "$.day", "$.sales"), &body()).contains("y path `$.sales` in item 0 matched nothing"));
    assert!(error(series("$.data[*]", "$.note", "$.orders"), &body()).contains("x path `$.note` in item 1"));
    assert!(error(stat("$.count"), &body()).contains("value path `$.count` matched nothing"));
    assert!(error(stat("$.data[*].orders"), &body()).contains("matched 2 values"));
}

#[test]
fn values_of_the_wrong_kind_are_errors() {
    assert!(error(series("$.data[*]", "$.day", "$.day"), &body()).contains("y path `$.day` in item 0 is not a number"));
    assert!(error(stat("$.data"), &body()).contains("is not a number"));
    assert!(error(stat("$.v"), &json!({"v": "NaN"})).contains("is not a number"));
    assert!(error(stat("$.v"), &json!({"v": null})).contains("is not a number"));
    assert!(error(series("$.data[*]", "$", "$.orders"), &body()).contains("not a text or number"));
}

#[test]
fn incomplete_or_invalid_rules_are_errors() {
    assert!(error(ExtractRule::default(), &body()).contains("needs `value`"));
    assert!(error(ExtractRule { items: Some("$.data[*]".into()), ..Default::default() }, &body()).contains("needs `value`"));
    assert!(error(ExtractRule { x: Some("$.day".into()), ..stat("$.total") }, &body()).contains("not both"));
    assert!(error(stat("total"), &body()).contains("value path `total`: invalid JSONPath at position 1"));
}

#[test]
fn rule_round_trips_through_serde() {
    let rule: ExtractRule = serde_json::from_value(json!({"value": "$.total"})).unwrap();
    assert_eq!(rule, stat("$.total"));
    assert_eq!(serde_json::from_value::<ExtractRule>(serde_json::to_value(&rule).unwrap()).unwrap(), rule);
}
