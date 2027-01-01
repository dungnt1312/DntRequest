//! Where the user saves a request that has no file yet, or a copy of one: the folders to choose from, the one
//! chosen at first, a name to start with, and the refusal of a taken name. For the save dialog; no tool calls this.

use crate::item_path::ItemPath;
use crate::request_model::RequestDoc;
use crate::workspace_store::{TreeNode, Workspace};
use anyhow::{Result, ensure};

/// For a request whose address gives no name.
const UNNAMED: &str = "New request";
const MAX_NAME_CHARS: usize = 80;

/// The tree without its requests.
pub fn folders_only(tree: Vec<TreeNode>) -> Vec<TreeNode> {
    tree.into_iter()
        .filter_map(|node| match node {
            TreeNode::Folder { path, children } => Some(TreeNode::Folder { path, children: folders_only(children) }),
            TreeNode::Request { .. } => None,
        })
        .collect()
}

pub fn has_folder(folders: &[TreeNode], wanted: &ItemPath) -> bool {
    folders.iter().any(|node| matches!(node, TreeNode::Folder { path, children } if path == wanted || has_folder(children, wanted)))
}

/// The first of `wanted` that still exists, else the first collection.
pub fn default_folder(folders: &[TreeNode], wanted: [Option<ItemPath>; 2]) -> Option<ItemPath> {
    let first = folders.iter().find_map(|node| if let TreeNode::Folder { path, .. } = node { Some(path.clone()) } else { None });
    wanted.into_iter().flatten().find(|path| has_folder(folders, path)).or(first)
}

/// "GET users id" for `GET {{base}}/users/{{id}}`. The query and a login in the address are left out: a name shows in
/// more places than the file's content.
pub fn suggested_name(doc: &RequestDoc) -> String {
    let url = doc.url.trim();
    let url = url.split(['?', '#']).next().unwrap_or_default();
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (host, path) = url.split_once('/').unwrap_or((url, ""));
    let host = host.rsplit('@').next().unwrap_or_default();
    // What a file name cannot hold, `~` (short names of Windows) and the braces of variables become spaces.
    let words = |text: &str| {
        let plain = text.replace(|c: char| c.is_control() || "<>:\"|?*\\/~{}".contains(c), " ");
        plain.split_whitespace().map(|word| word.trim_end_matches('.')).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
    };
    let place = Some(words(path)).filter(|text| !text.is_empty()).unwrap_or_else(|| words(host));
    if place.is_empty() {
        return UNNAMED.into();
    }
    let name: String = format!("{} {place}", doc.method).chars().take(MAX_NAME_CHARS).collect();
    let name = name.trim_end_matches(['.', ' ']);
    match ItemPath::parse(name) {
        Ok(path) if path.parent().is_none() => path.as_str().to_string(),
        _ => UNNAMED.into(),
    }
}

/// `name` in `folder` (`None` = the top of the workspace), which may be taken.
fn named(folder: Option<&ItemPath>, name: &str) -> Result<ItemPath> {
    ensure!(!name.trim().is_empty(), "Enter a name");
    ensure!(!name.contains(['/', '\\']), "a name can't contain / or \\");
    folder.map_or_else(|| ItemPath::parse(name), |folder| folder.join(name))
}

fn ensure_free(ws: &Workspace, path: &ItemPath) -> Result<()> {
    let place = path.parent().map(|folder| format!(" in {folder}")).unwrap_or_default();
    ensure!(!ws.exists(path), "\"{}\" already exists{place}. Choose another name.", path.name());
    Ok(())
}

/// The path for a new request. A request or folder of that name is an error, never overwritten.
pub fn place_for(ws: &Workspace, folder: &ItemPath, name: &str) -> Result<ItemPath> {
    let path = named(Some(folder), name)?;
    ensure_free(ws, &path)?;
    Ok(path)
}

/// `name` when it is free, else "name copy", "name copy 2", ...
pub fn free_name(ws: &Workspace, folder: Option<&ItemPath>, name: &str) -> Result<ItemPath> {
    let mut path = named(folder, name)?;
    let mut copies = 0;
    while ws.exists(&path) {
        copies += 1;
        path = named(folder, &if copies == 1 { format!("{name} copy") } else { format!("{name} copy {copies}") })?;
    }
    Ok(path)
}

/// A new folder in `parent`; without one, a new collection.
pub fn create_folder_in(ws: &Workspace, parent: Option<&ItemPath>, name: &str) -> Result<ItemPath> {
    let path = named(parent, name)?;
    ensure_free(ws, &path)?;
    ws.create_folder(&path)?;
    Ok(path)
}

/// "Save as": the request at a new place, with no yes to its captures or to value panels about it. The user
/// confirmed those of the original, or none; what the copy may do with the secrets of its collection is asked there.
pub fn save_copy(ws: &Workspace, path: &ItemPath, doc: &RequestDoc) -> Result<()> {
    ensure_free(ws, path)?;
    ws.write_request(path, doc)
}
