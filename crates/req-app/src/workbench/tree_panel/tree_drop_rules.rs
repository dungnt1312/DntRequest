//! Where a drop in the tree lands (pure): the zone of a row under the pointer and the
//! `move_item` arguments it means.

use req_core::item_path::ItemPath;
use req_core::workspace_store::TreeNode;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Zone {
    Before,
    Into,
    After,
}

#[derive(Clone, PartialEq)]
pub(super) struct DropTarget {
    /// `None` = the empty space below the tree (end of the root).
    pub item: Option<(ItemPath, bool)>,
    pub zone: Zone,
}

impl DropTarget {
    pub(super) fn is_on(&self, path: &ItemPath, is_folder: bool) -> bool {
        self.item.as_ref().is_some_and(|(p, f)| p == path && *f == is_folder)
    }
}

/// Zone under the pointer; `y` is its position in the row, 0 to 1. Below an unfolded folder's
/// header comes its content, so there "after" means inside.
pub(super) fn zone_at(y: f32, is_folder: bool, expanded: bool) -> Zone {
    match (is_folder, y) {
        (false, y) if y < 0.5 => Zone::Before,
        (false, _) => Zone::After,
        (true, y) if y < 0.25 => Zone::Before,
        (true, y) if y > 0.75 && !expanded => Zone::After,
        (true, _) => Zone::Into,
    }
}

fn children_of<'a>(tree: &'a [TreeNode], parent: Option<&ItemPath>) -> Option<&'a [TreeNode]> {
    let Some(parent) = parent else { return Some(tree) };
    tree.iter().find_map(|node| match node {
        TreeNode::Folder { path, children } if path == parent => Some(children.as_slice()),
        TreeNode::Folder { children, .. } => children_of(children, Some(parent)),
        TreeNode::Request { .. } => None,
    })
}

fn identity(node: &TreeNode) -> (&ItemPath, bool) {
    match node {
        TreeNode::Folder { path, .. } => (path, true),
        TreeNode::Request { path, .. } => (path, false),
    }
}

/// `(destination folder, position)` for `move_item`; `None` when the drop is refused or would
/// change nothing.
pub(super) fn resolve_drop(tree: &[TreeNode], from: &ItemPath, is_folder: bool, target: &DropTarget) -> Option<(Option<ItemPath>, Option<usize>)> {
    let parent = match (&target.item, target.zone) {
        (None, _) => None,
        (Some((path, true)), Zone::Into) => Some(path.clone()),
        (Some((path, folder)), _) => {
            if path == from && *folder == is_folder {
                return None;
            }
            path.parent()
        }
    };
    if let Some(parent) = &parent {
        let (moved, into) = (from.as_str().to_lowercase(), parent.as_str().to_lowercase());
        if is_folder && (into == moved || into.starts_with(&format!("{moved}/"))) {
            return None;
        }
    }
    let same_parent = from.parent() == parent;
    let all = children_of(tree, parent.as_ref())?;
    let was = all.iter().position(|n| identity(n) == (from, is_folder));
    let siblings: Vec<_> = all.iter().map(identity).filter(|id| *id != (from, is_folder)).collect();
    let index = match &target.item {
        // Into a folder: its own ordering decides.
        _ if target.zone == Zone::Into && target.item.is_some() => return (!same_parent).then_some((parent, None)),
        None => siblings.len(),
        Some((path, folder)) => siblings.iter().position(|id| *id == (path, *folder))? + usize::from(target.zone == Zone::After),
    };
    (!same_parent || was != Some(index)).then_some((parent, Some(index)))
}

#[cfg(test)]
mod tests {
    use super::{DropTarget, Zone, resolve_drop, zone_at};
    use req_core::item_path::ItemPath;
    use req_core::workspace_store::TreeNode;

    fn path(text: &str) -> ItemPath {
        ItemPath::parse(text).unwrap()
    }

    fn tree() -> Vec<TreeNode> {
        let request = |p: &str| TreeNode::Request { path: path(p), method: "GET".into() };
        let sub = TreeNode::Folder { path: path("a/sub"), children: Vec::new() };
        vec![TreeNode::Folder { path: path("a"), children: vec![sub, request("a/one"), request("a/two")] }, request("loose")]
    }

    fn on(p: &str, is_folder: bool, zone: Zone) -> DropTarget {
        DropTarget { item: Some((path(p), is_folder)), zone }
    }

    #[test]
    fn zones_of_a_row() {
        assert_eq!(zone_at(0.4, false, false), Zone::Before);
        assert_eq!(zone_at(0.6, false, false), Zone::After);
        assert_eq!(zone_at(0.1, true, true), Zone::Before);
        assert_eq!(zone_at(0.9, true, true), Zone::Into);
        assert_eq!(zone_at(0.9, true, false), Zone::After);
    }

    #[test]
    fn reorders_and_moves() {
        let drop = |from: &str, folder: bool, target: DropTarget| resolve_drop(&tree(), &path(from), folder, &target);
        // Positions are counted without the dragged item.
        assert_eq!(drop("a/two", false, on("a/one", false, Zone::Before)), Some((Some(path("a")), Some(1))));
        assert_eq!(drop("a/one", false, on("a/two", false, Zone::After)), Some((Some(path("a")), Some(2))));
        assert_eq!(drop("loose", false, on("a/sub", true, Zone::Into)), Some((Some(path("a/sub")), None)));
        assert_eq!(drop("a/one", false, DropTarget { item: None, zone: Zone::After }), Some((None, Some(2))));
    }

    #[test]
    fn refuses_self_descendants_and_no_ops() {
        let drop = |from: &str, folder: bool, target: DropTarget| resolve_drop(&tree(), &path(from), folder, &target);
        assert_eq!(drop("a", true, on("a", true, Zone::Into)), None);
        assert_eq!(drop("a", true, on("a/sub", true, Zone::Into)), None);
        assert_eq!(drop("a", true, on("a/one", false, Zone::Before)), None);
        assert_eq!(drop("a/one", false, on("a/one", false, Zone::After)), None);
        assert_eq!(drop("a/one", false, on("a/two", false, Zone::Before)), None);
        assert_eq!(drop("a/one", false, on("a", true, Zone::Into)), None);
    }
}
