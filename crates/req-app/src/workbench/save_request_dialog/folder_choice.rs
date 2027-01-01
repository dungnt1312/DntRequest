//! The state of the folder picker, without any drawing: the folders, which are unfolded, and the chosen one.
//! Which rows show and what an arrow key does is the sidebar's logic (`tree_filter`, `tree_keyboard`).

use super::super::tree_panel::{Nav, NavKey, Row, matches_filter, navigate, visible_rows};
use req_core::item_path::ItemPath;
use req_core::save_destination::{default_folder, has_folder};
use req_core::workspace_store::TreeNode;
use std::collections::HashSet;

/// With more folders than this there is a filter box.
const LONG_TREE: usize = 8;

#[derive(Default)]
pub(super) struct FolderChoice {
    folders: Vec<TreeNode>,
    /// Folders that hold folders: only those can be unfolded.
    parents: HashSet<String>,
    count: usize,
    collapsed: HashSet<String>,
    pub selected: Option<ItemPath>,
    /// False until the tree was read once.
    pub loaded: bool,
}

impl FolderChoice {
    /// The tree was read. The first time everything but the way to the chosen folder is folded; later the choice
    /// stays while its folder exists.
    pub fn load(&mut self, folders: Vec<TreeNode>, wanted: [Option<ItemPath>; 2]) {
        self.folders = folders;
        self.parents.clear();
        self.count = 0;
        index(&self.folders, &mut self.parents, &mut self.count);
        if !self.loaded {
            self.collapsed = self.parents.clone();
            self.loaded = true;
        }
        if !self.selected.as_ref().is_some_and(|path| has_folder(&self.folders, path)) {
            self.selected = default_folder(&self.folders, wanted);
        }
        self.reveal();
    }

    /// Unfolds what is above the chosen folder.
    fn reveal(&mut self) {
        let mut above = self.selected.as_ref().and_then(ItemPath::parent);
        while let Some(folder) = above {
            self.collapsed.remove(folder.as_str());
            above = folder.parent();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    pub fn is_long(&self) -> bool {
        self.count > LONG_TREE
    }

    pub fn has_folders(&self, path: &ItemPath) -> bool {
        self.parents.contains(path.as_str())
    }

    pub fn rows(&self, filter: &str) -> Vec<Row> {
        visible_rows(&self.folders, &self.collapsed, filter)
    }

    pub fn position(&self, rows: &[Row]) -> Option<usize> {
        rows.iter().position(|row| Some(&row.path) == self.selected.as_ref())
    }

    pub fn toggle(&mut self, path: &ItemPath) {
        if self.has_folders(path) && !self.collapsed.remove(path.as_str()) {
            self.collapsed.insert(path.as_str().to_string());
        }
    }

    pub fn unfold(&mut self, path: &ItemPath) {
        self.collapsed.remove(path.as_str());
    }

    pub fn press(&mut self, key: NavKey, filter: &str) {
        let mut rows = self.rows(filter);
        // A folder without folders has nothing to fold: for the arrows it is a leaf, so Left goes to its parent.
        rows.iter_mut().for_each(|row| row.is_folder = self.has_folders(&row.path));
        match navigate(&rows, self.position(&rows), key) {
            Nav::Select(index) => self.selected = Some(rows[index].path.clone()),
            // Folding is off while filtering.
            Nav::Toggle(index) if filter.trim().is_empty() => self.toggle(&rows[index].path),
            Nav::Toggle(_) | Nav::Stay => {}
        }
    }

    /// The chosen folder is one that shows: the first match, when the filter hides the one chosen before.
    pub fn filter_changed(&mut self, filter: &str) {
        if filter.trim().is_empty() {
            return self.reveal();
        }
        let rows = self.rows(filter);
        if self.position(&rows).is_some() {
            return;
        }
        if let Some(row) = rows.iter().find(|row| matches_filter(filter, &row.path)) {
            self.selected = Some(row.path.clone());
        }
    }
}

fn index(nodes: &[TreeNode], parents: &mut HashSet<String>, count: &mut usize) {
    for node in nodes {
        let TreeNode::Folder { path, children } = node else { continue };
        *count += 1;
        if !children.is_empty() {
            parents.insert(path.as_str().to_string());
        }
        index(children, parents, count);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tree_panel::NavKey;
    use super::FolderChoice;
    use req_core::item_path::ItemPath;
    use req_core::workspace_store::TreeNode;

    fn path(text: &str) -> ItemPath {
        ItemPath::parse(text).unwrap()
    }

    fn folder(at: &str, children: Vec<TreeNode>) -> TreeNode {
        TreeNode::Folder { path: path(at), children }
    }

    fn tree() -> Vec<TreeNode> {
        vec![folder("billing", Vec::new()), folder("shop", vec![folder("shop/auth", vec![folder("shop/auth/tokens", Vec::new())]), folder("shop/users", Vec::new())])]
    }

    fn chosen(choice: &FolderChoice) -> &str {
        choice.selected.as_ref().map_or("", |path| path.as_str())
    }

    fn shown(choice: &FolderChoice, filter: &str) -> Vec<String> {
        choice.rows(filter).iter().map(|row| row.path.to_string()).collect()
    }

    #[test]
    fn opens_on_the_wanted_folder_with_only_the_way_to_it_unfolded() {
        let mut choice = FolderChoice::default();
        choice.load(tree(), [None, None]);
        assert_eq!((chosen(&choice), shown(&choice, "")), ("billing", vec!["billing".to_string(), "shop".into()]));
        let mut choice = FolderChoice::default();
        choice.load(tree(), [Some(path("shop/auth")), None]);
        assert_eq!((chosen(&choice), shown(&choice, "").len()), ("shop/auth", 4), "tokens stays folded away");
        // Read again after a folder was made: the choice stays, or falls back when it is gone.
        choice.selected = Some(path("shop/auth/tokens"));
        choice.load(tree(), [None, None]);
        assert_eq!((chosen(&choice), shown(&choice, "").len()), ("shop/auth/tokens", 5));
        choice.load(vec![folder("billing", Vec::new())], [None, None]);
        assert_eq!(chosen(&choice), "billing");
    }

    #[test]
    fn arrows_unfold_and_move() {
        let mut choice = FolderChoice::default();
        choice.load(tree(), [None, None]);
        for (key, wanted) in [(NavKey::Right, "billing"), (NavKey::Down, "shop"), (NavKey::Right, "shop"), (NavKey::Right, "shop/auth"), (NavKey::Down, "shop/users"), (NavKey::Left, "shop"), (NavKey::Up, "billing")] {
            choice.press(key, "");
            assert_eq!(chosen(&choice), wanted, "{key:?}");
        }
    }

    #[test]
    fn the_filter_never_leaves_a_hidden_folder_chosen_while_something_matches() {
        let mut choice = FolderChoice::default();
        choice.load(tree(), [None, None]);
        choice.filter_changed("tok");
        assert_eq!((chosen(&choice), shown(&choice, "tok")), ("shop/auth/tokens", vec!["shop".to_string(), "shop/auth".into(), "shop/auth/tokens".into()]));
        choice.filter_changed("");
        assert_eq!((chosen(&choice), shown(&choice, "").len()), ("shop/auth/tokens", 5), "still in view");
    }

    #[test]
    fn no_collection_leaves_nothing_chosen() {
        let mut choice = FolderChoice::default();
        choice.load(Vec::new(), [Some(path("gone")), None]);
        choice.press(NavKey::Down, "");
        assert!(choice.is_empty() && choice.selected.is_none());
    }
}
