//! Panel files: round trip, validation, rename / delete, and the reserved `dashboards` folder.

mod common;

use common::{Fixture, path, run_error};
use req_core::caller_policy::Caller;
use req_core::dashboard_panel_extract::ExtractRule;
use req_core::dashboard_panel_store::{ChartKind, Panel, PanelRef, delete_panel, free_panel_name, list_panels, load_panel, name_from_title, rename_panel, save_panel};
use req_core::request_model::RequestDoc;
use req_core::scheduled_check_store::{ScheduledCheck, find_check, list_checks, remove_check, save_check};
use req_core::workspace_store::TreeNode;
use serde_json::json;

fn panel() -> Panel {
    Panel {
        title: "Orders per day".into(),
        request: "shop/stats".into(),
        environment: Some("dev".into()),
        refresh_minutes: Some(5),
        rule: ExtractRule { items: Some("$.data[*]".into()), x: Some("$.day".into()), y: Some("$.orders".into()), value: None },
        chart: ChartKind::Bar,
        ..Default::default()
    }
}

#[test]
fn panels_round_trip_rename_and_delete() {
    let f = Fixture::new();
    f.ws.write_request(&path("shop/stats"), &RequestDoc::default()).unwrap();
    let id = PanelRef::new("shop", "orders").unwrap();
    save_panel(&f.ws, &id, &panel()).unwrap();
    assert_eq!(load_panel(&f.ws, &id).unwrap(), panel());
    assert!(f.file("shop/dashboards/orders.panel.json").contains("Orders per day"));
    assert_eq!(free_panel_name(&f.ws, "shop", "orders").unwrap().name, "orders 2");
    let renamed = rename_panel(&f.ws, &id, "daily").unwrap();
    assert_eq!(list_panels(&f.ws).unwrap(), [(renamed.clone(), Ok(panel()))].map(|(i, p)| (i, p.map_err(|e: String| e))));
    delete_panel(&f.ws, &renamed).unwrap();
    assert!(list_panels(&f.ws).unwrap().is_empty());
}

#[test]
fn bad_panels_are_refused_and_damaged_files_reported() {
    let f = Fixture::new();
    let id = PanelRef::new("shop", "p").unwrap();
    for bad in [
        Panel { title: " ".into(), ..panel() },
        Panel { request: "other/stats".into(), ..panel() },
        Panel { request: "shop".into(), ..panel() },
        Panel { request: "../x/y".into(), ..panel() },
        Panel { refresh_minutes: Some(0), ..panel() },
    ] {
        assert!(save_panel(&f.ws, &id, &bad).is_err(), "{bad:?}");
    }
    assert!(PanelRef::new("shop", "a/b").is_err() && PanelRef::new("shop/x", "a").is_err() && PanelRef::new("shop", "..").is_err());
    assert_eq!(name_from_title(" Orders: per / day. "), "Orders per day");
    save_panel(&f.ws, &id, &panel()).unwrap();
    std::fs::write(f.ws.root().join("shop/dashboards/broken.panel.json"), "{").unwrap();
    let listed = list_panels(&f.ws).unwrap();
    assert!(listed[0].1.as_ref().unwrap_err().contains("broken"), "{listed:?}");
    assert!(listed[1].1.is_ok());
}

#[test]
fn dashboards_folder_is_hidden_and_out_of_reach_of_item_tools() {
    let f = Fixture::new();
    f.ws.write_request(&path("shop/stats"), &RequestDoc::default()).unwrap();
    save_panel(&f.ws, &PanelRef::new("shop", "p").unwrap(), &panel()).unwrap();
    let tree = f.ws.tree().unwrap();
    let TreeNode::Folder { children, .. } = &tree[0] else { panic!("{tree:?}") };
    assert_eq!(children.len(), 1, "{children:?}");
    assert!(f.ws.delete(&path("shop/dashboards")).is_err());
    assert!(f.ws.rename(&path("shop/dashboards"), &path("shop/other")).is_err());
    let ctx = f.context(Caller::Mcp);
    let request = json!({"url": "http://a.test"});
    for (tool, args) in [
        ("save_request", json!({"path": "shop/dashboards/x", "request": request})),
        ("delete_item", json!({"path": "shop/dashboards"})),
        ("rename_item", json!({"from": "shop/stats", "to": "shop/Dashboards/stats"})),
    ] {
        assert!(run_error(&ctx, tool, args).contains("dashboards"), "{tool}");
    }
}

#[test]
fn checks_replace_per_request_and_ignore_bad_entries() {
    let f = Fixture::new();
    let check = |every, expect| ScheduledCheck { request: "shop/health".into(), folder: false, environment: None, every_minutes: every, expect_status: expect };
    assert!(save_check(&f.ws, check(0, 200)).is_err());
    assert!(save_check(&f.ws, check(1, 42)).is_err());
    save_check(&f.ws, check(1, 200)).unwrap();
    save_check(&f.ws, check(7, 204)).unwrap();
    assert_eq!(list_checks(&f.ws).unwrap(), [check(7, 204)]);
    assert_eq!(find_check(&f.ws, &path("shop/health")), Some(check(7, 204)));
    remove_check(&f.ws, &path("shop/health")).unwrap();
    assert!(list_checks(&f.ws).unwrap().is_empty());
    std::fs::write(f.ws.root().join("shop/dashboards/checks.json"), r#"{"checks":[{"request":"other/x","every_minutes":1},{"request":"shop/a","every_minutes":0},{"request":"shop/b","every_minutes":2}]}"#).unwrap();
    let kept = list_checks(&f.ws).unwrap();
    assert_eq!((kept.len(), kept[0].request.as_str(), kept[0].expect_status), (1, "shop/b", 200));
}
