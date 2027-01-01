//! Moving items and the manual order kept in `order.json`.

use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;
use req_core::workspace_store::{TreeNode, Workspace};
use req_core::workspace_trash::move_to_trash;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture {
    dir: PathBuf,
    ws: Workspace,
}

impl Fixture {
    fn new(requests: &[&str]) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("req-move-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        let ws = Workspace::open(dir.join("ws")).unwrap();
        for request in requests {
            ws.write_request(&path(request), &RequestDoc::default()).unwrap();
        }
        Self { dir, ws }
    }

    /// Names of the children of `folder` (`""` = root) in tree order; folders end with `/`.
    fn names(&self, folder: &str) -> Vec<String> {
        let mut nodes = self.ws.tree().unwrap();
        for part in folder.split('/').filter(|p| !p.is_empty()) {
            nodes = nodes
                .into_iter()
                .find_map(|node| match node {
                    TreeNode::Folder { path, children } if path.name() == part => Some(children),
                    _ => None,
                })
                .unwrap();
        }
        nodes
            .iter()
            .map(|node| match node {
                TreeNode::Folder { path, .. } => format!("{}/", path.name()),
                TreeNode::Request { path, .. } => path.name().to_string(),
            })
            .collect()
    }

    fn set_order(&self, folder: &str, text: &str) {
        std::fs::write(self.ws.root().join(folder).join("order.json"), text).unwrap();
    }

    fn move_to(&self, from: &str, to: Option<&str>, index: Option<usize>) -> anyhow::Result<ItemPath> {
        self.ws.move_item(&path(from), to.map(path).as_ref(), index)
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
fn order_file_is_optional_tolerant_and_hidden() {
    let f = Fixture::new(&["c/a", "c/b", "c/d", "c/sub/x"]);
    assert_eq!(f.names("c"), ["sub/", "a", "b", "d"]);
    f.set_order("c", r#"["ghost", "D", "sub"]"#);
    assert_eq!(f.names("c"), ["d", "sub/", "a", "b"]);
    f.set_order("c", "{ broken");
    assert_eq!(f.names("c"), ["sub/", "a", "b", "d"]);
    f.set_order("", r#"["zzz"]"#);
    assert_eq!(f.names(""), ["c/"]);
    for name in ["order.json", "c/Order.json", "c/order.json/x"] {
        assert!(f.ws.create_folder(&path(name)).is_err(), "{name}");
        assert!(f.ws.write_request(&path(name), &RequestDoc::default()).is_err(), "{name}");
    }
}

#[test]
fn index_reorders_within_a_folder_and_orders_collections() {
    let f = Fixture::new(&["c/a", "c/b", "c/d", "e/x"]);
    f.move_to("c/d", Some("c"), Some(0)).unwrap();
    assert_eq!(f.names("c"), ["d", "a", "b"]);
    f.move_to("c/d", Some("c"), Some(2)).unwrap();
    assert_eq!(f.names("c"), ["a", "b", "d"]);
    f.move_to("c/a", Some("c"), Some(99)).unwrap();
    assert_eq!(f.names("c"), ["b", "d", "a"]);
    f.move_to("c/a", Some("c"), None).unwrap();
    assert_eq!(f.names("c"), ["b", "d", "a"]);
    f.move_to("e", None, Some(0)).unwrap();
    assert_eq!(f.names(""), ["e/", "c/"]);
}

#[test]
fn move_across_collections() {
    let f = Fixture::new(&["one/r", "one/folder/inner", "two/a", "two/b"]);
    assert_eq!(f.move_to("one/r", Some("two"), Some(1)).unwrap(), path("two/r"));
    assert_eq!(f.names("two"), ["a", "r", "b"]);
    assert_eq!(f.move_to("one/folder", Some("two"), None).unwrap(), path("two/folder"));
    assert_eq!(f.names("two"), ["a", "r", "b", "folder/"], "unlisted items follow the listed ones");
    assert!(f.ws.exists(&path("two/folder/inner")) && f.names("one").is_empty());
    assert_eq!(f.move_to("two/folder", None, None).unwrap(), path("folder"));
    assert_eq!(f.names(""), ["folder/", "one/", "two/"]);
}

#[test]
fn refused_moves_change_nothing() {
    let f = Fixture::new(&["a/sub/x", "a/r", "b/r"]);
    for to in ["a", "a/sub", "A/SUB"] {
        assert!(f.move_to("a", Some(to), None).unwrap_err().to_string().contains("into itself"), "{to}");
    }
    assert!(f.move_to("a/r", Some("b"), Some(0)).unwrap_err().to_string().contains("already exists"));
    assert!(f.move_to("a/r", Some("nowhere"), None).is_err());
    assert!(f.move_to("a/r", Some("environments"), None).is_err());
    assert!(f.move_to("a/r", Some(".trash"), None).is_err());
    assert!(f.move_to("ghost", None, None).is_err());
    assert_eq!(f.names("a"), ["sub/", "r"]);
    assert!(!f.ws.exists(&path("nowhere")) && !f.ws.root().join("b/order.json").exists());
}

#[test]
fn order_survives_rename_move_and_delete() {
    let f = Fixture::new(&["c/a", "c/b", "c/d", "other/x"]);
    f.set_order("c", r#"["d", "b", "a"]"#);
    f.ws.rename(&path("c/b"), &path("c/zed")).unwrap();
    assert_eq!(f.names("c"), ["d", "zed", "a"]);
    f.ws.rename(&path("c/zed"), &path("c/Zed")).unwrap();
    assert_eq!(f.names("c"), ["d", "Zed", "a"]);
    f.ws.delete(&path("c/d")).unwrap();
    move_to_trash(&f.ws, &path("c/Zed")).unwrap();
    assert_eq!(std::fs::read_to_string(f.ws.root().join("c/order.json")).unwrap().replace(['\n', ' '], ""), r#"["a"]"#);
    // Moving out forgets the name; a leftover entry at the destination does not place it.
    f.set_order("other", r#"["a", "x"]"#);
    f.move_to("c/a", Some("other"), None).unwrap();
    assert_eq!(f.names("other"), ["x", "a"]);
    // A renamed folder keeps its own order.
    f.ws.rename(&path("other"), &path("renamed")).unwrap();
    assert_eq!(f.names("renamed"), ["x", "a"]);
}

#[test]
fn request_and_folder_of_one_name_keep_their_entry() {
    let f = Fixture::new(&["c/a", "c/a/child", "c/b"]);
    f.set_order("c", r#"["b", "a"]"#);
    f.ws.rename(&path("c/a"), &path("c/new")).unwrap();
    assert_eq!(f.names("c"), ["b", "a/", "new"]);
}

#[test]
fn new_items_go_last_where_there_is_an_order() {
    let f = Fixture::new(&["c/m", "c/k", "c/z/inner", "plain/b"]);
    f.set_order("c", r#"["m"]"#);
    assert_eq!(f.names("c"), ["m", "z/", "k"]);
    let write = |at: &str| f.ws.write_request(&path(at), &RequestDoc::default()).unwrap();
    write("c/b");
    assert_eq!(f.names("c"), ["m", "z/", "k", "b"], "what the order did not name stays where it was shown");
    write("c/a");
    f.ws.create_folder(&path("c/first")).unwrap();
    write("c/deep/er/x");
    assert_eq!(f.names("c"), ["m", "z/", "k", "b", "a", "first/", "deep/"]);
    // Writing again moves nothing, and neither does a request beside a folder of its name.
    write("c/b");
    write("c/deep/y");
    f.move_to("plain/b", Some("c/z"), None).unwrap();
    f.ws.create_folder(&path("c/z")).unwrap();
    assert_eq!(f.names("c"), ["m", "z/", "k", "b", "a", "first/", "deep/"]);
    assert_eq!(f.names("c/z"), ["b", "inner"], "no order, so by name");
    assert!(!f.ws.root().join("c/z/order.json").exists() && !f.ws.root().join("order.json").exists());
}

#[test]
fn what_comes_back_from_the_trash_goes_last_where_there_is_an_order() {
    let f = Fixture::new(&["c/m", "c/k", "c/a", "c/z/inner"]);
    f.set_order("c", r#"["m", "z", "a", "k"]"#);
    for (item, shown) in [("c/a", ["m", "z/", "k", "a"]), ("c/z", ["m", "k", "a", "z/"])] {
        let entry = req_core::workspace_trash::move_to_trash(&f.ws, &path(item)).unwrap();
        req_core::workspace_trash::restore(&f.ws, &entry).unwrap();
        assert_eq!(f.names("c"), shown);
    }
}

#[test]
fn move_item_tool() {
    let f = Fixture::new(&["c/a", "c/b", "d/x"]);
    let ctx = ToolContext { workspace: f.ws.clone(), environments: Default::default(), confirm_delete: Arc::new(|_| false), caller: req_core::caller_policy::Caller::Chat, confirm_send: Arc::new(|_| false), log: None, cancel: None, agent: Default::default() };
    let registry = default_registry();
    let moved = registry.run(&ctx, "move_item", &json!({"from": "c/b", "to_parent": "d", "index": 0})).unwrap();
    assert_eq!(moved["path"], "d/b");
    assert_eq!(f.names("d"), ["b", "x"]);
    assert_eq!(registry.run(&ctx, "move_item", &json!({"from": "d", "to_parent": "", "index": 0})).unwrap()["path"], "d");
    assert_eq!(f.names(""), ["d/", "c/"]);
    for bad in [json!({"from": "c/a", "index": -1}), json!({"from": "c/a", "index": "0"}), json!({"from": "c/a", "to_parent": "../x"}), json!({})] {
        assert!(registry.run(&ctx, "move_item", &bad).is_err(), "{bad}");
    }
}

#[test]
fn positions_skip_the_hidden_environments_folder() {
    let fixture = Fixture::new(&["shop/a", "shop/b"]);
    let environments = fixture.ws.root().join("shop/environments");
    std::fs::create_dir_all(&environments).unwrap();
    std::fs::write(environments.join("local.env.json"), "{}").unwrap();
    assert_eq!(fixture.names("shop"), ["a", "b"]);
    fixture.move_to("shop/a", Some("shop"), Some(1)).unwrap();
    assert_eq!(fixture.names("shop"), ["b", "a"]);
}
