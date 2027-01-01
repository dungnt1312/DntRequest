//! Tests of the collection / request files on real temp folders.

use req_core::item_path::ItemPath;
use req_core::request_model::{KeyValue, RequestBody, RequestDoc};
use req_core::workspace_store::{TreeNode, Workspace, change_counter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("req-ws-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn workspace() -> (TempDir, Workspace) {
    let dir = TempDir::new();
    let ws = Workspace::open(dir.0.join("root")).unwrap();
    (dir, ws)
}

fn path(text: &str) -> ItemPath {
    ItemPath::parse(text).unwrap()
}

fn doc(method: &str) -> RequestDoc {
    RequestDoc { method: method.into(), url: "http://a.test".into(), ..Default::default() }
}

fn names(nodes: &[TreeNode]) -> Vec<String> {
    nodes
        .iter()
        .map(|node| match node {
            TreeNode::Folder { path, .. } => format!("{}/", path.name()),
            TreeNode::Request { path, .. } => path.name().to_string(),
        })
        .collect()
}

#[test]
fn open_creates_root() {
    let (_dir, ws) = workspace();
    assert!(ws.root().is_dir());
}

#[test]
fn write_then_read_request_roundtrip() {
    let (_dir, ws) = workspace();
    let original = RequestDoc {
        method: "POST".into(),
        url: "{{base}}/users".into(),
        params: vec![KeyValue::new("page", "1")],
        body: RequestBody::Raw { content_type: "application/json".into(), text: "{}".into() },
        docs: "create user".into(),
        ..Default::default()
    };
    ws.write_request(&path("api/create v1.2"), &original).unwrap();
    assert_eq!(ws.read_request(&path("api/create v1.2")).unwrap(), original);
    assert!(ws.root().join("api/create v1.2.req.json").is_file(), "dots in names are kept");
}

#[test]
fn write_creates_parent_folders() {
    let (_dir, ws) = workspace();
    ws.write_request(&path("shop/users/admin/get user"), &doc("GET")).unwrap();
    let file = ws.root().join("shop/users/admin/get user.req.json");
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("\n  \"method\": \"GET\""), "pretty JSON: {text}");
}

#[test]
fn tree_lists_folders_first_then_names_and_hides_environments() {
    let (_dir, ws) = workspace();
    for name in ["beta", "Alpha", "zoo/b", "zoo/A", "Mid/x"] {
        ws.write_request(&path(name), &doc("PUT")).unwrap();
    }
    ws.create_folder(&path("empty")).unwrap();
    std::fs::create_dir_all(ws.root().join("environments")).unwrap();
    std::fs::write(ws.root().join("environments/dev.env.json"), "{}").unwrap();
    std::fs::write(ws.root().join("notes.txt"), "x").unwrap();
    std::fs::write(ws.root().join("other.json"), "{}").unwrap();

    let tree = ws.tree().unwrap();
    assert_eq!(names(&tree), ["empty/", "Mid/", "zoo/", "Alpha", "beta"]);
    let TreeNode::Folder { children, .. } = &tree[2] else { panic!("zoo is a folder") };
    assert_eq!(names(children), ["A", "b"]);
    assert_eq!(children[0], TreeNode::Request { path: path("zoo/A"), method: "PUT".into() });
}

#[test]
fn corrupt_request_still_appears_in_tree() {
    let (_dir, ws) = workspace();
    std::fs::write(ws.root().join("bad.req.json"), "{ not json").unwrap();
    assert_eq!(ws.tree().unwrap(), [TreeNode::Request { path: path("bad"), method: "?".into() }]);
    assert!(ws.read_request(&path("bad")).unwrap_err().to_string().contains("bad"));
}

#[test]
fn rename_moves_requests_and_folders() {
    let (_dir, ws) = workspace();
    ws.write_request(&path("a/one"), &doc("GET")).unwrap();
    ws.rename(&path("a/one"), &path("b/c/two")).unwrap();
    assert!(!ws.exists(&path("a/one")));
    assert!(ws.exists(&path("b/c/two")));
    ws.rename(&path("b"), &path("d/e")).unwrap();
    assert!(!ws.exists(&path("b")));
    assert!(ws.exists(&path("d/e/c/two")));
}

#[test]
fn rename_refuses_existing_target() {
    let (_dir, ws) = workspace();
    ws.write_request(&path("one"), &doc("GET")).unwrap();
    ws.write_request(&path("two"), &doc("POST")).unwrap();
    ws.create_folder(&path("folder")).unwrap();
    assert!(ws.rename(&path("one"), &path("two")).is_err());
    assert!(ws.rename(&path("one"), &path("folder")).is_err());
    assert!(ws.rename(&path("folder"), &path("two")).is_err());
    assert_eq!(ws.read_request(&path("two")).unwrap().method, "POST");
    assert!(ws.exists(&path("one")));
    let missing = ws.rename(&path("nope"), &path("three")).unwrap_err();
    assert!(missing.to_string().contains("nope"));
}

#[test]
fn rename_refuses_folder_into_itself_and_leaves_no_litter() {
    let (_dir, ws) = workspace();
    ws.create_folder(&path("a")).unwrap();
    assert!(ws.rename(&path("a"), &path("a/b/c")).is_err());
    assert!(!ws.exists(&path("a/b")));
}

#[cfg(windows)]
#[test]
fn rename_can_change_letter_case_only() {
    let (_dir, ws) = workspace();
    ws.write_request(&path("login"), &doc("GET")).unwrap();
    ws.rename(&path("login"), &path("Login")).unwrap();
    assert_eq!(names(&ws.tree().unwrap()), ["Login"]);
}

#[test]
fn delete_folder_is_recursive() {
    let (_dir, ws) = workspace();
    ws.write_request(&path("a/b/c"), &doc("GET")).unwrap();
    ws.delete(&path("a")).unwrap();
    assert!(!ws.exists(&path("a")));
    assert!(ws.tree().unwrap().is_empty());
}

#[test]
fn delete_request_keeps_folder_of_same_name() {
    let (_dir, ws) = workspace();
    ws.write_request(&path("a"), &doc("GET")).unwrap();
    ws.write_request(&path("a/child"), &doc("GET")).unwrap();
    ws.delete(&path("a")).unwrap();
    assert!(ws.exists(&path("a/child")));
}

#[test]
fn delete_missing_item_is_error_with_path() {
    let (_dir, ws) = workspace();
    let error = ws.delete(&path("ghost/item")).unwrap_err();
    assert!(error.to_string().contains("ghost/item"));
}

#[test]
fn read_missing_request_is_error_with_path() {
    let (_dir, ws) = workspace();
    let error = ws.read_request(&path("shop/missing")).unwrap_err();
    assert!(error.to_string().contains("shop/missing"));
}

#[test]
fn change_counter_grows_on_write_delete_rename() {
    let (_dir, ws) = workspace();
    let mut last = change_counter();
    let mut grew = |step: &str| {
        let now = change_counter();
        assert!(now > last, "{step} did not bump the counter");
        last = now;
    };
    ws.create_folder(&path("f")).unwrap();
    grew("create_folder");
    ws.write_request(&path("f/a"), &doc("GET")).unwrap();
    grew("write");
    ws.rename(&path("f/a"), &path("f/b")).unwrap();
    grew("rename");
    ws.delete(&path("f/b")).unwrap();
    grew("delete");
}

#[test]
fn store_never_leaves_root() {
    let (dir, ws) = workspace();
    for bad in ["../out", "a/../../out", "/abs", "C:/out", "a\\..\\out"] {
        assert!(ItemPath::parse(bad).is_err(), "{bad}");
    }
    ws.write_request(&path("in/side"), &doc("GET")).unwrap();
    ws.rename(&path("in"), &path("moved")).unwrap();
    let outside: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(outside, [ws.root().to_path_buf()]);
    assert!(Path::new(&ws.root().join("moved/side.req.json")).starts_with(ws.root()));
}

#[test]
fn environments_folder_is_not_reachable_as_an_item() {
    let (_dir, ws) = workspace();
    std::fs::create_dir_all(ws.root().join("environments")).unwrap();
    for name in ["environments", "Environments/x"] {
        assert!(ws.write_request(&path(name), &doc("GET")).is_err());
        assert!(ws.create_folder(&path(name)).is_err());
        assert!(!ws.exists(&path(name)));
    }
    assert!(ws.delete(&path("environments")).is_err());
    assert!(ws.root().join("environments").is_dir());
    ws.write_request(&path("shop/environments/x"), &doc("GET")).unwrap();
}

#[test]
fn request_file_with_unknown_fields_and_missing_fields_still_loads() {
    let (_dir, ws) = workspace();
    let text = "\u{feff}{\"url\":\"http://a.test\",\"future\":true}";
    std::fs::write(ws.root().join("hand.req.json"), text).unwrap();
    let loaded = ws.read_request(&path("hand")).unwrap();
    assert_eq!((loaded.method.as_str(), loaded.url.as_str()), ("GET", "http://a.test"));
}
