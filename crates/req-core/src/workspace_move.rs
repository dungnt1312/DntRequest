//! Moving an item into another folder, optionally to a chosen position in its manual order.

use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::workspace_listing::list_children;
use crate::workspace_order::{same_name, write_order};
use crate::workspace_store::{Workspace, bump_change_counter, hidden_from_tree};
use anyhow::{Context, Result, ensure};
use std::path::Path;

impl Workspace {
    /// Moves the request (preferred when both exist) or folder `from` into `to_parent` (`None` =
    /// workspace root). `index` is its position among the destination's children as `tree()` lists
    /// them without it; `None` leaves the order alone. Returns the new path.
    pub fn move_item(&self, from: &ItemPath, to_parent: Option<&ItemPath>, index: Option<usize>) -> Result<ItemPath> {
        let is_request = self.request_file(from)?.is_file();
        ensure!(is_request || self.folder(from)?.is_dir(), "no request or folder found at {from}");
        let dir = match to_parent {
            Some(parent) => self.folder(parent)?,
            None => self.root().to_path_buf(),
        };
        if let Some(parent) = to_parent {
            let (moved, into) = (fold(from.as_str()), fold(parent.as_str()));
            ensure!(is_request || (into != moved && !into.starts_with(&format!("{moved}/"))), "cannot move folder {from} into itself or one of its subfolders");
            ensure!(dir.is_dir(), "no folder found at {parent}");
        }
        let stays = match (from.parent(), to_parent) {
            (None, None) => true,
            (Some(a), Some(b)) => same_name(a.as_str(), b.as_str()),
            _ => false,
        };
        let to = if stays {
            from.clone()
        } else {
            let to = match to_parent {
                Some(parent) => parent.join(from.name())?,
                None => ItemPath::parse(from.name())?,
            };
            ensure!(!self.exists(&to), "an item named \"{}\" already exists at {to}", to.name());
            self.rename(from, &to)?;
            to
        };
        if let Some(index) = index {
            place(&dir, to_parent, to.name(), is_request, index).with_context(|| format!("{to} is in place, but its position could not be saved"))?;
            bump_change_counter();
        }
        Ok(to)
    }
}

fn place(dir: &Path, parent: Option<&ItemPath>, name: &str, is_request: bool, index: usize) -> Result<()> {
    let siblings: Vec<(String, bool)> = list_children(dir, parent)?
        .into_iter()
        // Positions count what `tree()` shows.
        .filter(|child| !(child.is_dir && hidden_from_tree(&child.file, &child.path)))
        .map(|child| (child.path.name().to_string(), child.is_dir))
        .filter(|(n, is_dir)| !(same_name(n, name) && *is_dir != is_request))
        .collect();
    let mut names: Vec<String> = Vec::new();
    for (sibling, _) in &siblings {
        if !same_name(sibling, name) && !names.iter().any(|n| same_name(n, sibling)) {
            names.push(sibling.clone());
        }
    }
    let anchor = siblings.iter().skip(index).find(|(n, _)| !same_name(n, name));
    let at = anchor.and_then(|(anchor, _)| names.iter().position(|n| same_name(n, anchor))).unwrap_or(names.len());
    names.insert(at, name.to_string());
    Ok(write_order(dir, &names)?)
}
