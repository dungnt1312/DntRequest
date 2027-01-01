//! The trash on real temp folders, directly and through the tools.

use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;
use req_core::workspace_store::{TreeNode, Workspace};
use req_core::workspace_trash::{TrashEntry, list_trash, move_to_trash, prune_trash, restore};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture {
    dir: PathBuf,
    ws: Workspace,
}

impl Fixture {
    fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("req-trash-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        let ws = Workspace::open(dir.join("ws")).unwrap();
        Self { dir, ws }
    }

    fn write(&self, at: &str, method: &str) {
        self.ws.write_request(&path(at), &RequestDoc { method: method.into(), ..Default::default() }).unwrap();
    }

    fn method(&self, at: &str) -> String {
        self.ws.read_request(&path(at)).unwrap().method
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn path(text: &str) -> ItemPath {
    ItemPath::parse(text).unwrap()
}

#[test]
fn request_round_trip() {
    let f = Fixture::new();
    f.write("shop/users/get", "PUT");
    let entry = move_to_trash(&f.ws, &path("shop/users/get")).unwrap();
    assert!(!f.ws.exists(&path("shop/users/get")));
    assert!(f.ws.root().join(".trash").join(&entry.id).join("shop/users/get.req.json").is_file());
    assert_eq!((entry.path.as_str(), entry.is_folder), ("shop/users/get", false));
    assert_eq!(list_trash(&f.ws).unwrap(), [entry.clone()]);

    assert_eq!(restore(&f.ws, &entry).unwrap(), path("shop/users/get"));
    assert_eq!(f.method("shop/users/get"), "PUT");
    assert!(list_trash(&f.ws).unwrap().is_empty());
    assert!(restore(&f.ws, &entry).is_err(), "an entry is restored once");
}

#[test]
fn folder_with_children_round_trip_even_when_the_parent_is_gone() {
    let f = Fixture::new();
    f.write("shop/users/a", "GET");
    f.write("shop/users/deep/b", "POST");
    let users = move_to_trash(&f.ws, &path("shop/users")).unwrap();
    let shop = move_to_trash(&f.ws, &path("shop")).unwrap();
    assert!(users.is_folder && f.ws.tree().unwrap().is_empty());
    assert_eq!(list_trash(&f.ws).unwrap(), [shop, users.clone()], "newest first");

    assert_eq!(restore(&f.ws, &users).unwrap(), path("shop/users"));
    assert_eq!((f.method("shop/users/a"), f.method("shop/users/deep/b")), ("GET".into(), "POST".into()));
}

#[test]
fn taken_name_is_restored_beside_it() {
    let f = Fixture::new();
    f.write("c/r", "GET");
    let first = move_to_trash(&f.ws, &path("c/r")).unwrap();
    f.write("c/r", "POST");
    let second = move_to_trash(&f.ws, &path("c/r")).unwrap();
    f.write("c/r", "PUT");
    assert_eq!(restore(&f.ws, &first).unwrap(), path("c/r (restored)"));
    assert_eq!(restore(&f.ws, &second).unwrap(), path("c/r (restored 2)"));
    assert_eq!((f.method("c/r"), f.method("c/r (restored)"), f.method("c/r (restored 2)")), ("PUT".into(), "GET".into(), "POST".into()));

    let folder = move_to_trash(&f.ws, &path("c")).unwrap();
    f.write("c/other", "GET");
    assert_eq!(restore(&f.ws, &folder).unwrap(), path("c (restored)"));
    assert!(f.ws.exists(&path("c/other")) && f.ws.exists(&path("c (restored)/r")));
}

#[test]
fn prune_removes_only_old_entries() {
    let f = Fixture::new();
    assert_eq!(prune_trash(&f.ws, 0).unwrap(), 0);
    f.write("new", "GET");
    move_to_trash(&f.ws, &path("new")).unwrap();
    // An entry from 1970, and a file that is not ours.
    let trash = f.ws.root().join(".trash");
    std::fs::create_dir_all(trash.join("1000-0")).unwrap();
    std::fs::write(trash.join("1000-0/old.req.json"), "{}").unwrap();
    std::fs::write(trash.join("1000-0.json"), r#"{"path":"old","is_folder":false}"#).unwrap();
    std::fs::write(trash.join("keep.txt"), "x").unwrap();

    assert_eq!(list_trash(&f.ws).unwrap().len(), 2);
    assert_eq!(prune_trash(&f.ws, 60_000).unwrap(), 1);
    assert_eq!(list_trash(&f.ws).unwrap().len(), 1);
    assert!(!trash.join("1000-0").exists() && !trash.join("1000-0.json").exists());
    assert_eq!(prune_trash(&f.ws, 0).unwrap(), 1);
    assert!(list_trash(&f.ws).unwrap().is_empty() && trash.join("keep.txt").is_file());
}

#[test]
fn trash_is_hidden_and_not_reachable_as_an_item() {
    let f = Fixture::new();
    f.write("r", "GET");
    let entry = move_to_trash(&f.ws, &path("r")).unwrap();
    assert!(f.ws.tree().unwrap().is_empty());
    for name in [".trash", ".Trash/x", &format!(".trash/{}/r", entry.id)] {
        let item = path(name);
        assert!(f.ws.write_request(&item, &RequestDoc::default()).is_err(), "{name}");
        assert!(f.ws.create_folder(&item).is_err(), "{name}");
        assert!(f.ws.read_request(&item).is_err() && !f.ws.exists(&item), "{name}");
        assert!(f.ws.delete(&item).is_err() && move_to_trash(&f.ws, &item).is_err(), "{name}");
    }
    f.write("shop/.trash/x", "GET");
    assert!(matches!(f.ws.tree().unwrap()[..], [TreeNode::Folder { .. }]));
}

#[test]
fn forged_entries_do_not_reach_other_files() {
    let f = Fixture::new();
    f.write("r", "GET");
    let entry = move_to_trash(&f.ws, &path("r")).unwrap();
    for id in ["..", "../..", "1-1/../..", "abc", ""] {
        let forged = TrashEntry { id: id.into(), ..entry.clone() };
        assert!(restore(&f.ws, &forged).is_err(), "{id:?}");
    }
    // A record that points outside the workspace is refused.
    std::fs::write(f.ws.root().join(".trash").join(format!("{}.json", entry.id)), r#"{"path":"../out","is_folder":false}"#).unwrap();
    assert!(restore(&f.ws, &entry).is_err());
    assert!(list_trash(&f.ws).unwrap().is_empty());
    assert!(move_to_trash(&f.ws, &path("missing")).unwrap_err().to_string().contains("missing"));
}

#[test]
fn delete_and_restore_through_the_tools() {
    let f = Fixture::new();
    f.write("col/a", "PATCH");
    let mut ctx = ToolContext { workspace: f.ws.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: req_core::caller_policy::Caller::Chat, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() };
    let run = |ctx: &ToolContext, name: &str, args: Value| default_registry().run(ctx, name, &args);

    let refused = run(&ctx, "delete_item", json!({"path": "col/a"})).unwrap();
    assert_eq!(refused["deleted"], false);
    assert!(f.ws.exists(&path("col/a")) && !f.ws.root().join(".trash").exists());

    ctx.confirm_delete = Arc::new(|_| true);
    let deleted = run(&ctx, "delete_item", json!({"path": "col/a"})).unwrap();
    assert_eq!(deleted["deleted"], true);
    assert!(!f.ws.exists(&path("col/a")));
    let restored = run(&ctx, "restore_item", json!({"trash_id": deleted["trash_id"]})).unwrap();
    assert_eq!(restored["path"], "col/a");
    assert_eq!(f.method("col/a"), "PATCH");
    assert!(run(&ctx, "restore_item", json!({"trash_id": deleted["trash_id"]})).is_err());
    assert!(run(&ctx, "restore_item", json!({})).is_err());
}
