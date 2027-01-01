use req_core::json_path_filter::parse;
use req_core::json_path_pick::{LeafKind, split_at_index, tree_lines};
use serde_json::json;

#[test]
fn every_line_has_a_path_that_finds_its_value() {
    let body = json!({"data": [{"day": "Mon", "odd key": 1}, {"day": "Tue"}, {}, {}, {}], "total": "19"});
    let lines = tree_lines(&body, 100);
    for line in &lines {
        assert_eq!(parse(&line.path).unwrap().select(&body).len(), 1, "{}", line.path);
    }
    assert!(lines.iter().all(|l| !l.path.contains("[3]")), "long arrays are folded");
    assert_eq!(lines.iter().find(|l| l.path == "$.total").unwrap().kind, LeafKind::Number);
    assert_eq!(tree_lines(&body, 3).len(), 3);
}

#[test]
fn a_path_in_an_array_splits_into_items_and_field() {
    assert_eq!(split_at_index("$.data[2].day"), Some(("$.data[*]".into(), "$.day".into())));
    assert_eq!(split_at_index("$[0]"), Some(("$[*]".into(), "$".into())));
    assert_eq!(split_at_index("$.a[1].b[0]['x y']"), Some(("$.a[1].b[*]".into(), "$['x y']".into())));
    assert_eq!(split_at_index("$.total"), None);
    assert_eq!(split_at_index("$['a[b]']"), None);
}
