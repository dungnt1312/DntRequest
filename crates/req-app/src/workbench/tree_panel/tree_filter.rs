//! Pure tree logic: which rows are visible (folding and the filter box), and how paths change when
//! an item is renamed or moved.

use req_core::item_path::ItemPath;
use req_core::workspace_store::{TreeNode, Workspace};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub depth: usize,
    pub path: ItemPath,
    pub is_folder: bool,
    /// Empty for folders.
    pub method: String,
    pub expanded: bool,
}

/// Every word of `filter` must appear in "method path" (the path ends with the name).
fn matches(filter: &[String], method: &str, path: &ItemPath) -> bool {
    let text = format!("{method} {path}").to_lowercase();
    filter.iter().all(|word| text.contains(word))
}

fn words(filter: &str) -> Vec<String> {
    filter.split_whitespace().map(str::to_lowercase).collect()
}

/// Whether the folder itself is a match, not only something in it.
pub(crate) fn matches_filter(filter: &str, folder: &ItemPath) -> bool {
    matches(&words(filter), "", folder)
}

/// Rows in display order. While filtering, folding is ignored and the ancestors of every match
/// stay visible.
pub(crate) fn visible_rows(tree: &[TreeNode], collapsed: &HashSet<String>, filter: &str) -> Vec<Row> {
    let words = words(filter);
    let mut rows = Vec::new();
    collect(tree, collapsed, &words, 0, &mut rows);
    rows
}

fn collect(nodes: &[TreeNode], collapsed: &HashSet<String>, words: &[String], depth: usize, rows: &mut Vec<Row>) {
    for node in nodes {
        match node {
            TreeNode::Request { path, method } => {
                if matches(words, method, path) {
                    rows.push(Row { depth, path: path.clone(), is_folder: false, method: method.clone(), expanded: false });
                }
            }
            TreeNode::Folder { path, children } => {
                let expanded = !words.is_empty() || !collapsed.contains(path.as_str());
                let at = rows.len();
                rows.push(Row { depth, path: path.clone(), is_folder: true, method: String::new(), expanded });
                if expanded {
                    collect(children, collapsed, words, depth + 1, rows);
                }
                if !words.is_empty() && rows.len() == at + 1 && !matches(words, "", path) {
                    rows.pop();
                }
            }
        }
    }
}

/// Where `path` is after `from` became `to`; `None` when it is not affected.
pub(crate) fn retarget(path: &ItemPath, from: &ItemPath, to: &ItemPath, is_folder: bool) -> Option<ItemPath> {
    if !is_folder {
        return (path == from).then(|| to.clone());
    }
    if path == from {
        return Some(to.clone());
    }
    let rest = path.as_str().strip_prefix(&format!("{from}/"))?;
    to.join(rest).ok()
}

/// The file of the request at `path`.
pub(crate) fn request_file(ws: &Workspace, path: &ItemPath) -> PathBuf {
    let mut file = path.parts().fold(ws.root().to_path_buf(), |dir, part| dir.join(part)).into_os_string();
    // Of a WebSocket or of a request.
    file.push(if ws.is_websocket(path) { ".ws.json" } else { ".req.json" });
    file.into()
}

/// The stores act on the request when a request and a folder share a name, so a folder operation
/// on such a pair must be refused.
pub(crate) fn ambiguous_folder(ws: &Workspace, path: &ItemPath, is_folder: bool) -> Option<String> {
    (is_folder && request_file(ws, path).is_file()).then(|| format!("A request and a folder are both named \"{}\". Rename the request first.", path.name()))
}

#[cfg(test)]
mod tests {
    use super::{Row, retarget, visible_rows};
    use req_core::item_path::ItemPath;
    use req_core::workspace_store::TreeNode;
    use std::collections::HashSet;

    fn path(text: &str) -> ItemPath {
        ItemPath::parse(text).unwrap()
    }

    fn tree() -> Vec<TreeNode> {
        let request = |p: &str, m: &str| TreeNode::Request { path: path(p), method: m.into() };
        vec![
            TreeNode::Folder { path: path("shop"), children: vec![TreeNode::Folder { path: path("shop/users"), children: vec![request("shop/users/Get user", "GET"), request("shop/users/Create user", "POST")] }, request("shop/health", "GET")] },
            TreeNode::Folder { path: path("empty"), children: Vec::new() },
        ]
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.path.name()).collect()
    }

    #[test]
    fn folding_hides_children() {
        let collapsed = HashSet::from(["shop/users".to_string()]);
        assert_eq!(names(&visible_rows(&tree(), &collapsed, "")), ["shop", "users", "health", "empty"]);
    }

    #[test]
    fn filter_keeps_ancestors_and_ignores_folding() {
        let collapsed = HashSet::from(["shop".to_string()]);
        assert_eq!(names(&visible_rows(&tree(), &collapsed, "post")), ["shop", "users", "Create user"]);
        assert_eq!(names(&visible_rows(&tree(), &collapsed, "get USERS/")), ["shop", "users", "Get user"]);
        assert_eq!(names(&visible_rows(&tree(), &collapsed, "empty")), ["empty"]);
        assert!(visible_rows(&tree(), &collapsed, "nothing").is_empty());
    }

    #[test]
    fn retarget_follows_renames() {
        let (from, to) = (path("shop/users"), path("shop/people"));
        assert_eq!(retarget(&path("shop/users/a"), &from, &to, true), Some(path("shop/people/a")));
        assert_eq!(retarget(&path("shop/users"), &from, &to, false), Some(to.clone()));
        assert_eq!(retarget(&path("shop/users/a"), &from, &to, false), None);
        assert_eq!(retarget(&path("shop/users-old/a"), &from, &to, true), None);
    }
}
