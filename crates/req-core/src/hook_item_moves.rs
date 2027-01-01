//! What happens to the approved hooks when the user renames or moves an item in the app: they stay approved at their new
//! place, and the lists of skipped hooks follow the folders they name. A copy, or a move by an agent or on disk, waits.

use crate::approvals_inbox_captures::has_store;
use crate::hook_approvals::{HookApprovals, change};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::request_hooks::{HookPlace, HookSlot, moved_skip_name, skip_text};
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};

/// See `Workspace::rename`.
pub fn rename_by_user(ws: &Workspace, from: &ItemPath, to: &ItemPath) -> Result<()> {
    let taken = Taken::from(ws, from)?;
    ws.rename(from, to)?;
    taken.put(ws, to)
}

/// See `Workspace::move_item`.
pub fn move_by_user(ws: &Workspace, from: &ItemPath, to_parent: Option<&ItemPath>, index: Option<usize>) -> Result<ItemPath> {
    let taken = Taken::from(ws, from)?;
    let to = ws.move_item(from, to_parent, index)?;
    taken.put(ws, &to)?;
    Ok(to)
}

/// The list with the new names of the folders below `from`; `None` = it names none of them.
fn moved_list(list: &[String], from: &ItemPath, to: &ItemPath) -> Option<Vec<String>> {
    let moved: Vec<Option<String>> = list.iter().map(|entry| moved_skip_name(entry, from, to)).collect();
    moved.iter().any(Option::is_some).then(|| moved.into_iter().zip(list).map(|(new, old)| new.unwrap_or_else(|| old.clone())).collect())
}

/// The yeses at and below an item before it moves.
struct Taken {
    from: ItemPath,
    is_request: bool,
    /// Text by place; only what the yes really is to.
    hooks: Vec<(HookPlace, String)>,
}

impl Taken {
    fn from(ws: &Workspace, from: &ItemPath) -> Result<Self> {
        let is_request = ws.item_file(from)?.is_file();
        let mut hooks = Vec::new();
        // Places are relative to the collection, so its own rename changes none.
        if from.parent().is_some() && has_store(ws, from.collection())? {
            let approvals = HookApprovals::of(&TrustedCollection::open(ws, from.collection())?);
            for (key, yes) in &approvals.approved {
                let place = HookPlace::of_key(key).filter(|place| place.is_at_or_below(from, is_request));
                hooks.extend(place.filter(|place| approvals.waiting(place, &yes.text).is_none()).map(|place| (place, yes.text.clone())));
            }
        }
        Ok(Self { from: from.clone(), is_request, hooks })
    }

    /// Only requests below the folder can name it, and only inside a collection a name goes on meaning the same.
    fn renames_folder(&self, to: &ItemPath) -> bool {
        !self.is_request && self.from.parent().is_some() && to.parent().is_some() && same_name(self.from.collection(), to.collection())
    }

    /// The yes to a list goes on to the list with the new names; one that waited still waits.
    fn text_after(&self, place: &HookPlace, text: &str, to: &ItemPath) -> String {
        let list = Some(text).filter(|_| place.slot() == HookSlot::Skip && self.renames_folder(to)).and_then(|text| serde_json::from_str::<Vec<String>>(text).ok());
        list.and_then(|list| moved_list(&list, &self.from, to)).map_or_else(|| text.to_string(), |list| skip_text(&list))
    }

    fn put(self, ws: &Workspace, to: &ItemPath) -> Result<()> {
        if self.from == *to {
            return Ok(());
        }
        if self.renames_folder(to) {
            for path in ws.request_paths_in(to)? {
                // One that cannot be read is not sent either.
                let Ok(doc) = ws.read_request(&path) else { continue };
                if let Some(skip_inherited) = moved_list(&doc.skip_inherited, &self.from, to) {
                    ws.write_request(&path, &crate::request_model::RequestDoc { skip_inherited, ..doc }).with_context(|| format!("{to} has its new name, but {path} still skips hooks by the old one"))?;
                }
            }
        }
        if self.hooks.is_empty() || to.parent().is_none() {
            return Ok(());
        }
        change(ws, self.from.collection(), |approvals| self.hooks.iter().for_each(|(place, _)| approvals.approve(place, "")))?;
        change(ws, to.collection(), |approvals| {
            // What once stood there says nothing about what stands there now.
            approvals.approved.retain(|key, _| !HookPlace::of_key(key).is_some_and(|place| place.is_at_or_below(to, self.is_request)));
            for (place, text) in &self.hooks {
                approvals.approve(&place.moved(&self.from, to), &self.text_after(place, text, to));
            }
        })
    }
}
