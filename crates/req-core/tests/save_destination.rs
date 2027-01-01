//! Where the user saves a request: the folders on offer, the one chosen at first, the name, a taken name, and
//! that a copy is as unconfirmed in its new place as a request somebody else wrote there.

mod common;

use common::{Fixture, TOKEN, echo_server, path};
use req_core::approvals_inbox::{PendingKind, pending_approvals};
use req_core::capture_approvals::{confirm_captures, pending_captures};
use req_core::dashboard_panel_store::{Panel, PanelRef, save_panel};
use req_core::environment_store::{EnvVar, Environment};
use req_core::item_path::ItemPath;
use req_core::request_captures::Capture;
use req_core::request_model::{KeyValue, RequestDoc};
use req_core::response_value_rule::ValueRule;
use req_core::save_destination::{create_folder_in, default_folder, folders_only, free_name, place_for, save_copy, suggested_name};
use req_core::value_panel_approvals::{panel_waits, save_panel_of_user};
use req_core::workspace_store::TreeNode;

fn request(url: &str) -> RequestDoc {
    RequestDoc { url: url.into(), ..Default::default() }
}

fn flat(nodes: &[TreeNode]) -> Vec<String> {
    let mut all = Vec::new();
    for node in nodes {
        match node {
            TreeNode::Folder { path, children } => {
                all.push(path.to_string());
                all.extend(flat(children));
            }
            TreeNode::Request { path, .. } => all.push(format!("request {path}")),
        }
    }
    all
}

#[test]
fn only_folders_are_offered_nested_and_without_app_folders() {
    let f = Fixture::new();
    f.shop_dev("http://a.test", 1);
    for name in ["shop/auth/tokens/refresh", "shop/health", "billing/list", "loose"] {
        f.ws.write_request(&path(name), &request("http://a.test")).unwrap();
    }
    f.ws.create_folder(&path("empty")).unwrap();
    assert_eq!(flat(&folders_only(f.ws.tree().unwrap())), ["billing", "empty", "shop", "shop/auth", "shop/auth/tokens"]);
}

#[test]
fn the_sidebar_comes_first_then_the_last_folder_then_the_first_collection() {
    let f = Fixture::new();
    f.ws.create_folder(&path("shop/auth")).unwrap();
    f.ws.create_folder(&path("billing")).unwrap();
    let folders = folders_only(f.ws.tree().unwrap());
    let chosen = |sidebar: Option<&str>, last: Option<&str>| default_folder(&folders, [sidebar.map(path), last.map(path)]).map(|p| p.to_string());
    assert_eq!(chosen(Some("shop/auth"), Some("billing")).as_deref(), Some("shop/auth"));
    assert_eq!(chosen(None, Some("shop")).as_deref(), Some("shop"));
    assert_eq!(chosen(Some("gone"), Some("shop/auth")).as_deref(), Some("shop/auth"), "a folder deleted meanwhile");
    assert_eq!(chosen(Some("gone"), Some("gone/too")).as_deref(), Some("billing"));
    assert_eq!(default_folder(&[], [Some(path("shop")), None]), None, "no collection yet");
}

#[test]
fn a_name_is_made_from_method_and_path() {
    let name = |method: &str, url: &str| suggested_name(&RequestDoc { method: method.into(), ..request(url) });
    assert_eq!(name("GET", "{{base}}/users/{{id}}"), "GET users id");
    assert_eq!(name("POST", "https://api.example.com/v1.2/login/"), "POST v1.2 login");
    assert_eq!(name("GET", "/users/:id"), "GET users id");
    assert_eq!(name("GET", "https://api.example.com:8443"), "GET api.example.com 8443");
    assert_eq!(name("GET", "{{base}}"), "GET base");
    assert_eq!(name("GET", "https://a.test/a|b/c~1/d."), "GET a b c 1 d");
    assert_eq!(name("GET", "  "), "New request");
    assert_eq!(name("GET", "https:///"), "New request");
    // Neither a password in the address nor anything of the query belongs in a file name.
    assert_eq!(name("GET", "https://bob:hunter2@a.test?key=abc"), "GET a.test");
    assert_eq!(name("GET", "https://a.test/x?key=abc#frag"), "GET x");
    let long = name("GET", &format!("https://a.test/{}", "segment/".repeat(60)));
    assert!(long.chars().count() <= 80 && ItemPath::parse(&long).unwrap().as_str() == long, "{long}");
}

#[test]
fn a_taken_name_is_refused_and_nothing_is_overwritten() {
    let f = Fixture::new();
    f.ws.write_request(&path("shop/login"), &request("http://first.test")).unwrap();
    f.ws.create_folder(&path("shop/auth")).unwrap();
    let error = |name: &str| place_for(&f.ws, &path("shop"), name).unwrap_err().to_string();
    assert!(error("login").contains("\"login\" already exists in shop"), "{}", error("login"));
    assert!(error(" auth ").contains("already exists"), "a folder has the name");
    if cfg!(windows) {
        assert!(error("LOGIN").contains("already exists"));
    }
    assert!(error("").contains("name"));
    for bad in ["a/b", "a\\b", "..", "a:b"] {
        assert!(place_for(&f.ws, &path("shop"), bad).is_err(), "{bad}");
    }
    assert_eq!(place_for(&f.ws, &path("shop/auth"), " login ").unwrap(), path("shop/auth/login"));
    // The name was free when the user chose it, and is not any more.
    assert!(save_copy(&f.ws, &path("shop/login"), &request("http://second.test")).unwrap_err().to_string().contains("already exists"));
    assert_eq!(f.ws.read_request(&path("shop/login")).unwrap().url, "http://first.test");
}

#[test]
fn a_copy_gets_the_first_free_name() {
    let f = Fixture::new();
    let mut names = Vec::new();
    for _ in 0..3 {
        let free = free_name(&f.ws, Some(&path("shop")), "login").unwrap();
        f.ws.write_request(&free, &request("http://a.test")).unwrap();
        names.push(free.to_string());
    }
    assert_eq!(names, ["shop/login", "shop/login copy", "shop/login copy 2"]);
    assert_eq!(free_name(&f.ws, None, "login").unwrap(), path("login"));
}

#[test]
fn folders_and_collections_are_created_once() {
    let f = Fixture::new();
    assert_eq!(create_folder_in(&f.ws, Some(&path("shop")), " auth ").unwrap(), path("shop/auth"));
    assert_eq!(create_folder_in(&f.ws, None, "billing").unwrap(), path("billing"));
    assert!(f.ws.root().join("shop/auth").is_dir() && f.ws.root().join("billing").is_dir());
    assert!(create_folder_in(&f.ws, Some(&path("shop")), "auth").unwrap_err().to_string().contains("already exists in shop"));
    assert!(create_folder_in(&f.ws, None, "billing").unwrap_err().to_string().contains("already exists"));
    assert!(create_folder_in(&f.ws, None, "a/b").is_err());
    assert!(create_folder_in(&f.ws, None, "environments").is_err(), "reserved");
}

/// `dev` with the same address in both collections: only the collection differs.
fn two_collections() -> (Fixture, RequestDoc) {
    let (base, port, _) = echo_server();
    let f = Fixture::new();
    f.shop_dev(&base, port);
    f.ws.create_folder(&path("other")).unwrap();
    let variables = vec![EnvVar { secret: false, ..EnvVar::new("base", &base) }, EnvVar::new("token", "")];
    f.environments("other").save(&Environment { name: "dev".into(), variables, ..Default::default() }).unwrap();
    let capture = Capture { path: "$.session".into(), into: "token".into(), ..Default::default() };
    let doc = RequestDoc { headers: vec![KeyValue::new("X-Key", "{{token}}")], captures: vec![capture], ..request("{{base}}/login") };
    f.ws.write_request(&path("shop/login"), &doc).unwrap();
    confirm_captures(&f.ws, &path("shop/login"), &doc, &[]).unwrap();
    (f, doc)
}

fn waits(f: &Fixture, at: &str) -> bool {
    !pending_captures(&f.ws, &path(at), &f.ws.read_request(&path(at)).unwrap()).unwrap().is_empty()
}

#[test]
fn a_copy_in_another_collection_waits_for_its_own_yes_to_captures() {
    let (f, doc) = two_collections();
    save_copy(&f.ws, &path("other/login"), &doc).unwrap();
    assert!(!waits(&f, "shop/login"), "the original keeps its yes");
    assert!(waits(&f, "other/login"), "the copy has none");
    let listed: Vec<String> = pending_approvals(&f.ws).items.iter().filter_map(|item| if let PendingKind::Captures(waiting) = &item.kind { Some(waiting.path.to_string()) } else { None }).collect();
    assert_eq!(listed, ["other/login"], "and is listed like any other that waits");
    // As if an agent had written the same request there.
    f.ws.write_request(&path("other/written"), &doc).unwrap();
    assert_eq!(waits(&f, "other/written"), waits(&f, "other/login"));

    // Edits made before "Save as" are not confirmed by it either, also in the same collection.
    let edited = RequestDoc { url: "{{base}}/elsewhere".into(), ..doc.clone() };
    save_copy(&f.ws, &path("shop/edited"), &edited).unwrap();
    assert!(waits(&f, "shop/edited"));

    let text = f.file("other/login.req.json");
    assert!(text.contains("{{token}}") && !text.contains(TOKEN), "secrets stay names: {text}");
}

#[test]
fn a_copy_does_not_confirm_a_value_panel_of_the_other_collection() {
    let (f, doc) = two_collections();
    let panel = |request: &str| Panel { title: "N".into(), request: request.into(), response_value: Some(ValueRule { path: "$.n".into(), ..Default::default() }), ..Default::default() };
    let (own, there) = (PanelRef::new("shop", "n").unwrap(), PanelRef::new("other", "n").unwrap());
    save_panel_of_user(&f.ws, &own, &panel("shop/login")).unwrap();
    // Written by somebody else, for a request that is not there yet.
    save_panel(&f.ws, &there, &panel("other/login")).unwrap();
    save_copy(&f.ws, &path("other/login"), &doc).unwrap();
    assert!(!panel_waits(&f.ws, &own, &panel("shop/login")).unwrap());
    assert!(panel_waits(&f.ws, &there, &panel("other/login")).unwrap());
}
