//! Hook scripts as they stand in the files of a request, a folder and a collection, and how the places they stand in
//! are named. A script in a file is only a proposal: what runs is decided by `hook_approvals`.

use crate::item_path::ItemPath;
use crate::name_match::fold;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The scripts of one place. An empty text is no script.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hooks {
    /// Runs before the request is sent and may change it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    /// Runs when the answer is there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub after: String,
    /// Scripts of another program, kept for the user to read. They never run, so no yes is about them: nothing but the file,
    /// the Hooks section and the tool that reads the item may use this field.
    #[serde(skip_serializing_if = "ImportedScripts::is_empty")]
    pub imported: ImportedScripts,
}

/// See `postman_script_notes`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportedScripts {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub after: String,
}

impl ImportedScripts {
    pub fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty()
    }
}

impl Hooks {
    /// There is nothing to write into a file.
    pub(crate) fn is_nothing(&self) -> bool {
        self.is_empty() && self.imported.is_empty()
    }

    /// The scripts that can run, and nothing else.
    pub(crate) fn without_imported(self) -> Self {
        Self { imported: ImportedScripts::default(), ..self }
    }

    /// There is no script to run.
    pub fn is_empty(&self) -> bool {
        is_no_script(&self.before) && is_no_script(&self.after)
    }

    /// The script in `slot`; `Skip` has none.
    pub fn script(&self, slot: HookSlot) -> &str {
        match slot {
            HookSlot::Before => &self.before,
            HookSlot::After => &self.after,
            HookSlot::Skip => "",
        }
    }
}

/// Blank text does nothing, so somebody who replaces a script by a line break has removed it.
pub(crate) fn is_no_script(text: &str) -> bool {
    text.trim().is_empty()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HookSlot {
    Before,
    After,
    /// Not a script: the list of inherited hooks a request skips.
    Skip,
}

impl HookSlot {
    fn word(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
            Self::Skip => "skip",
        }
    }
}

/// A folder and a request may have the same path, so the path alone names no place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HookOwner {
    /// Also the collection itself, whose path is empty.
    Folder,
    Request,
}

/// Where a script stands. Relative to the collection, which may be renamed.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HookPlace {
    owner: HookOwner,
    /// Folded, `/`-separated, without the collection.
    path: String,
    slot: HookSlot,
}

fn inside_collection(path: &ItemPath) -> String {
    path.as_str().split_once('/').map(|(_, rest)| fold(rest)).unwrap_or_default()
}

impl HookPlace {
    /// `folder` may be the collection itself.
    pub fn folder(folder: &ItemPath, slot: HookSlot) -> Self {
        Self { owner: HookOwner::Folder, path: inside_collection(folder), slot }
    }

    pub fn request(request: &ItemPath, slot: HookSlot) -> Self {
        Self { owner: HookOwner::Request, path: inside_collection(request), slot }
    }

    pub fn slot(&self) -> HookSlot {
        self.slot
    }

    pub fn is_request(&self) -> bool {
        self.owner == HookOwner::Request
    }

    /// Without the collection; empty for the collection itself.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// How the vault names it. No part can hold a `:`: it is not allowed in a file name.
    pub(crate) fn key(&self) -> String {
        let owner = if self.is_request() { "request" } else { "folder" };
        format!("{}:{owner}:{}", self.slot.word(), self.path)
    }

    pub(crate) fn of_key(key: &str) -> Option<Self> {
        let mut parts = key.splitn(3, ':');
        let word = parts.next()?;
        let slot = [HookSlot::Before, HookSlot::After, HookSlot::Skip].into_iter().find(|slot| slot.word() == word)?;
        let owner = match parts.next()? {
            "folder" => HookOwner::Folder,
            "request" => HookOwner::Request,
            _ => return None,
        };
        Some(Self { owner, path: parts.next()?.to_string(), slot })
    }

    /// Whether it belongs to the item at `item`, or to one inside that folder.
    pub(crate) fn is_at_or_below(&self, item: &ItemPath, item_is_request: bool) -> bool {
        let at = inside_collection(item);
        if self.path == at {
            return self.is_request() == item_is_request;
        }
        !item_is_request && (at.is_empty() || self.path.strip_prefix(&at).is_some_and(|rest| rest.starts_with('/')))
    }

    /// The same place once `from`, which it is at or below, is `to`.
    pub(crate) fn moved(&self, from: &ItemPath, to: &ItemPath) -> Self {
        let rest = self.path.strip_prefix(&inside_collection(from)).unwrap_or_default();
        Self { path: format!("{}{rest}", inside_collection(to)), ..self.clone() }
    }

    /// What a request writes into `skipInherited` to skip it. The word `collection` alone stands for the collection, so a
    /// folder directly in it that has this name gets a `/` in front, with which no path begins.
    pub fn skip_name(&self) -> String {
        skip_name(&self.path, self.slot.word())
    }
}

const COLLECTION: &str = "collection";

fn skip_name(path: &str, slot: &str) -> String {
    match path {
        "" => format!("{COLLECTION}.{slot}"),
        COLLECTION => format!("/{COLLECTION}.{slot}"),
        path => format!("{path}.{slot}"),
    }
}

/// What an entry of `skipInherited` is called once the folder `from` is `to`; `None` = it is about something else.
pub(crate) fn moved_skip_name(entry: &str, from: &ItemPath, to: &ItemPath) -> Option<String> {
    let entry = fold(entry.trim());
    let (path, slot) = entry.rsplit_once('.')?;
    if path == COLLECTION {
        return None;
    }
    let rest = path.strip_prefix('/').unwrap_or(path).strip_prefix(&inside_collection(from))?;
    (rest.is_empty() || rest.starts_with('/')).then(|| skip_name(&format!("{}{rest}", inside_collection(to)), slot))
}

/// `collection before`, `folder auth after`, `request before`, `list of skipped hooks`.
impl fmt::Display for HookPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.slot, self.owner) {
            (HookSlot::Skip, _) => f.write_str("list of skipped hooks"),
            (slot, HookOwner::Request) => write!(f, "request {}", slot.word()),
            (slot, HookOwner::Folder) if self.path.is_empty() => write!(f, "collection {}", slot.word()),
            (slot, HookOwner::Folder) => write!(f, "folder {} {}", self.path, slot.word()),
        }
    }
}

/// The list `skipInherited` of a request as the text a yes is to: order, case and repetition do not matter.
pub fn skip_text(list: &[String]) -> String {
    let mut names: Vec<String> = list.iter().map(|name| fold(name.trim())).filter(|name| !name.is_empty()).collect();
    names.sort();
    names.dedup();
    // As JSON, so that one odd entry cannot look like two.
    if names.is_empty() { String::new() } else { serde_json::to_string_pretty(&names).unwrap_or_default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_survives_its_key() {
        let path = |text| ItemPath::parse(text).unwrap();
        for slot in [HookSlot::Before, HookSlot::After, HookSlot::Skip] {
            for place in [HookPlace::folder(&path("shop"), slot), HookPlace::folder(&path("Shop/Auth"), slot), HookPlace::request(&path("shop/auth"), slot)] {
                assert_eq!(HookPlace::of_key(&place.key()), Some(place));
            }
        }
        assert_ne!(HookPlace::folder(&path("shop/auth"), HookSlot::Before).key(), HookPlace::request(&path("shop/auth"), HookSlot::Before).key());
        assert_eq!(HookPlace::of_key("later:folder:auth"), None);
    }

    #[test]
    fn a_folder_called_collection_has_a_name_of_its_own() {
        let path = |text| ItemPath::parse(text).unwrap();
        let name = |folder| HookPlace::folder(&path(folder), HookSlot::Before).skip_name();
        assert_eq!([name("shop"), name("shop/collection"), name("shop/collection/a")], ["collection.before", "/collection.before", "collection/a.before"]);
        let moved = |entry, from, to| moved_skip_name(entry, &path(from), &path(to));
        assert_eq!(moved("Auth.before", "shop/auth", "shop/login").as_deref(), Some("login.before"));
        assert_eq!(moved("auth/v1.2.after", "shop/auth", "shop/x/auth").as_deref(), Some("x/auth/v1.2.after"));
        assert_eq!(moved("auth.after", "shop/auth", "shop/collection").as_deref(), Some("/collection.after"));
        assert_eq!(moved("/collection.after", "shop/collection", "shop/auth").as_deref(), Some("auth.after"));
        for other in ["authors.before", "collection.before", "auth"] {
            assert_eq!(moved(other, "shop/auth", "shop/login"), None, "{other}");
        }
        assert_eq!(moved("collection.before", "shop/collection", "shop/login"), None, "that is the collection itself");
    }

    #[test]
    fn a_skip_list_is_the_same_in_any_order() {
        let list = |names: &[&str]| skip_text(&names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
        assert_eq!(list(&["auth.after", "Collection.before", ""]), list(&[" collection.before", "auth.after", "auth.after"]));
        assert_ne!(list(&["a.after\nb.after"]), list(&["a.after", "b.after"]));
        assert_eq!(list(&["  "]), "");
    }
}