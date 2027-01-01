//! One change a chat tool made (or proposes to make) to the workspace, with what is needed to do it
//! and to take it back. Applying and reverting use the same stores as the app, so renames keep a
//! collection's secrets attached and deletes go through the trash.

use crate::agent_variable_write::write_variables;
use crate::api_tool_environments::known_environment;
use crate::app_paths::write_file_atomic;
use crate::collection_environment_store::CollectionEnvironments;
use crate::chat_change_capture::panel_rel;
use crate::dashboard_panel_rename::PanelRename;
use crate::default_environment_choice::{default_to_first_environment, forget_default};
use crate::collection_settings::{CollectionSettings, SETTINGS_FILE};
use crate::environment_change::EnvironmentChange;
use crate::environment_store::Environment;
use crate::folder_colors::{FolderColors, set_folder_color};
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::response_examples_store::example_of_rel;
use crate::workspace_store::{Workspace, bump_change_counter};
use crate::workspace_trash::{list_trash, move_to_trash, restore};
use crate::variable_edit::VariableEdit;
use crate::workspace_order::{is_still_ordered, order_after, put_order, read_order_text};
use anyhow::{Context, Result, anyhow, ensure};

/// `order.json` files as they were, keyed by path relative to the workspace.
pub type Orders = Vec<(String, Option<String>)>;

/// Held in memory only: environment snapshots contain secret values. So no `Debug`.
#[derive(Clone)]
pub enum Change {
    /// A request file written; `None` = the file did not / does not exist.
    File { rel: String, before: Option<String>, after: Option<String> },
    /// A folder created. `implicit` ones were parents of a written file.
    Folder { rel: String, implicit: bool },
    /// Rename or move; `position` is `Some` for `move_item` (with its wanted index).
    Move { from: ItemPath, to: ItemPath, position: Option<Option<usize>>, orders: Orders },
    Delete { path: ItemPath, trash_id: Option<String>, orders: Orders },
    Restore { path: ItemPath, trash_id: String },
    /// Variables of one environment set by one call.
    Variables { collection: String, environment: String, edits: Vec<VariableEdit>, before: Option<Environment>, after: Option<Environment> },
    /// A whole environment of a collection that an import or an agent made.
    NewEnvironment { collection: String, environment: Environment },
    /// The colour of a folder, which is in no file of the workspace.
    Color { folder: ItemPath, before: Option<String>, after: Option<String> },
    RenamePanel(Box<PanelRename>),
    /// `names` first among the items of `parent` (`None` = the collections). `before` is the text of `order.json`, `after`
    /// all items in their new order.
    Order { parent: Option<ItemPath>, names: Vec<String>, before: Option<String>, after: Vec<String> },
    Environment(EnvironmentChange),
}

pub(crate) fn color_of(ws: &Workspace, folder: &ItemPath) -> Option<String> {
    FolderColors::load(ws).of(folder).map(String::from)
}

pub(crate) fn read_rel(ws: &Workspace, rel: &str) -> Option<String> {
    std::fs::read_to_string(ws.root().join(rel)).ok()
}

fn write_rel(ws: &Workspace, rel: &str, content: Option<&str>) -> Result<()> {
    let file = ws.root().join(rel);
    let done = match content {
        Some(text) => file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| write_file_atomic(&file, text.as_bytes())),
        None => std::fs::remove_file(&file),
    };
    done.with_context(|| format!("couldn't write {rel}"))?;
    bump_change_counter();
    Ok(())
}

fn restore_orders(ws: &Workspace, orders: &Orders) {
    for (rel, content) in orders {
        // Only the order of the tree: failing to put it back is not worth failing an undo.
        if read_rel(ws, rel) != *content {
            let _ = write_rel(ws, rel, content.as_deref());
        }
    }
}

fn trash_entry_restore(ws: &Workspace, trash_id: &str) -> Result<ItemPath> {
    let entry = list_trash(ws)?.into_iter().find(|e| e.id == trash_id).ok_or_else(|| anyhow!("it is no longer in the trash"))?;
    restore(ws, &entry)
}

fn load_environment(ws: &Workspace, collection: &str, name: &str) -> Result<Option<Environment>> {
    let store = CollectionEnvironments::open(ws, collection)?;
    match store.find(name)? {
        Some(found) => Ok(Some(store.load(&found)?)),
        None => Ok(None),
    }
}

fn remove_environment(ws: &Workspace, collection: &str, name: &str) -> Result<()> {
    CollectionEnvironments::open(ws, collection)?.delete(name)?;
    forget_default(ws, collection, name)
}

/// All of `changes` or none of them: what was done is taken back when a later one fails.
pub(crate) fn apply_together(changes: &mut [Change], ws: &Workspace) -> Result<()> {
    changes.iter().try_for_each(|change| change.check_applicable(ws))?;
    for at in 0..changes.len() {
        if let Err(error) = changes[at].apply(ws) {
            // Best effort: the first error is the one to report.
            changes[..at].iter().rev().for_each(|done| drop(done.revert(ws)));
            return Err(error);
        }
    }
    Ok(())
}

impl Change {
    /// The file written.
    pub(crate) fn rel(&self) -> Option<&str> {
        if let Change::File { rel, .. } = self { Some(rel) } else { None }
    }

    /// What this change touches, lower case; changes with overlapping keys depend on each other.
    pub(crate) fn keys(&self) -> Vec<String> {
        let keys = match self {
            // An example needs its request.
            Change::File { rel, .. } => vec![example_of_rel(rel).map_or(rel.trim_end_matches(crate::workspace_store::REQUEST_SUFFIX), |(request, _)| request).to_string()],
            Change::Folder { implicit: true, .. } => Vec::new(),
            Change::Folder { rel, .. } => vec![rel.clone()],
            Change::Move { from, to, .. } => vec![from.to_string(), to.to_string()],
            Change::Delete { path, .. } | Change::Restore { path, .. } | Change::Color { folder: path, .. } => vec![path.to_string()],
            Change::Variables { collection, environment, .. } | Change::NewEnvironment { collection, environment: Environment { name: environment, .. } } => vec![format!("{collection}/environments/{environment}")],
            Change::RenamePanel(rename) => vec![panel_rel(&rename.from), panel_rel(&rename.to)],
            // An item that is only proposed has to be there before it can be put in order.
            Change::Order { parent, names, .. } => names.iter().map(|name| parent.as_ref().map_or_else(|| name.clone(), |parent| format!("{parent}/{name}"))).collect(),
            Change::Environment(change) => change.keys(),
        };
        keys.into_iter().map(|k| k.to_lowercase()).collect()
    }

    /// Fails when the workspace no longer looks the way it did right after this change.
    pub(crate) fn check_revertible(&self, ws: &Workspace) -> Result<()> {
        match self {
            Change::File { rel, after, .. } => ensure!(read_rel(ws, rel) == *after, "{rel} was changed since"),
            Change::Move { from, to, .. } if from != to => {
                ensure!(ws.exists(to), "{to} is not there any more");
                ensure!(!ws.exists(from) || from.as_str().eq_ignore_ascii_case(to.as_str()), "{from} is taken again");
            }
            Change::Variables { collection, environment, after, .. } => {
                ensure!(load_environment(ws, collection, environment)? == *after, "environment {environment} of {collection} was changed since")
            }
            Change::NewEnvironment { collection, environment } => {
                ensure!(load_environment(ws, collection, &environment.name)?.as_ref() == Some(environment), "environment {} of {collection} was changed since", environment.name)
            }
            Change::Color { folder, after, .. } => ensure!(color_of(ws, folder) == *after, "the color of {folder} was changed since"),
            Change::RenamePanel(rename) => rename.check_revertible(ws)?,
            Change::Order { parent, after, .. } => ensure!(is_still_ordered(ws, parent.as_ref(), after), "the order of {} was changed since", parent.as_ref().map_or("the collections", ItemPath::as_str)),
            Change::Environment(change) => change.check_revertible(ws)?,
            _ => {}
        }
        Ok(())
    }

    /// Fails when the change would overwrite something that is not as it was when the change was made up.
    fn check_applicable(&self, ws: &Workspace) -> Result<()> {
        if let Change::File { rel, before, .. } = self {
            ensure!(read_rel(ws, rel) == *before || self.with_new_default(ws).is_some(), "{rel} was changed since the AI proposed this");
        }
        if let Change::RenamePanel(rename) = self {
            rename.check_applicable(ws)?;
        }
        if let Change::Color { folder, before, .. } = self {
            ensure!(color_of(ws, folder) == *before, "the color of {folder} was changed since the AI proposed this");
        }
        Ok(())
    }

    /// The change of a collection's settings on top of a default environment that came since, because the
    /// AI made the first one or the user said yes to another: that is no change of what this one is about.
    fn with_new_default(&self, ws: &Workspace) -> Option<Change> {
        let Change::File { rel, before: Some(before), after: Some(after) } = self else { return None };
        rel.strip_suffix(SETTINGS_FILE)?.strip_suffix('/').filter(|collection| !collection.contains('/'))?;
        let settings = |text: &str| serde_json::from_str::<CollectionSettings>(text).ok();
        let now = read_rel(ws, rel)?;
        let (current, old, new) = (settings(&now)?, settings(before)?, settings(after)?);
        let same = |a: &Option<String>, b: &Option<String>| a.as_deref().map(fold) == b.as_deref().map(fold);
        let only_the_default = current.default_environment != old.default_environment && same(&old.default_environment, &new.default_environment) && CollectionSettings { default_environment: old.default_environment.clone(), ..current.clone() } == old;
        let after = serde_json::to_string_pretty(&CollectionSettings { default_environment: current.default_environment, ..new }).ok()?;
        only_the_default.then(|| Change::File { rel: rel.clone(), before: Some(now), after: Some(after) })
    }

    /// Does the change (again).
    pub(crate) fn apply(&mut self, ws: &Workspace) -> Result<()> {
        self.check_applicable(ws)?;
        if let Some(rebased) = self.with_new_default(ws) {
            *self = rebased;
        }
        match self {
            Change::File { rel, after, .. } => write_rel(ws, rel, after.as_deref())?,
            Change::Folder { rel, .. } => {
                std::fs::create_dir_all(ws.root().join(&*rel)).with_context(|| format!("couldn't create folder {rel}"))?;
                bump_change_counter();
            }
            Change::Move { from, to, position: Some(index), .. } => {
                ws.move_item(from, to.parent().as_ref(), *index)?;
            }
            Change::Move { from, to, .. } => ws.rename(from, to)?,
            Change::Delete { path, trash_id, .. } => *trash_id = Some(move_to_trash(ws, path)?.id),
            Change::Restore { trash_id, .. } => {
                trash_entry_restore(ws, trash_id)?;
            }
            Change::Variables { collection, environment, edits, before, after } => {
                *before = known_environment(ws, collection, environment);
                write_variables(ws, collection, environment, edits, before.as_ref())?;
                *after = load_environment(ws, collection, environment)?;
            }
            Change::NewEnvironment { collection, environment } => {
                let store = CollectionEnvironments::open(ws, collection)?;
                // One whose file is gone still has its secrets and its policy in the vault: `save` would replace them.
                ensure!(store.find(&environment.name)?.is_none() && !store.trusted.current()?.has_environment(&environment.name), "environment {} of {collection} exists already", environment.name);
                store.save(environment)?;
                default_to_first_environment(ws, collection, &environment.name)?;
            }
            Change::Color { folder, after, .. } => {
                ensure!(ws.folder(folder)?.is_dir(), "folder not found: {folder}");
                set_folder_color(ws, folder, after.as_deref())?;
            }
            Change::RenamePanel(rename) => rename.apply(ws)?,
            Change::Order { parent, names, before, after } => {
                // Items may have come or gone since it was proposed.
                *after = order_after(ws, parent.as_ref(), names)?;
                *before = read_order_text(ws, parent.as_ref());
                put_order(ws, parent.as_ref(), Some(&serde_json::to_string_pretty(after)?))?;
            }
            Change::Environment(change) => change.apply(ws)?,
        }
        Ok(())
    }

    /// The collections it takes place in.
    pub(crate) fn collections(&self) -> Vec<String> {
        let of = |path: &ItemPath| path.collection().to_string();
        match self {
            Change::File { rel, .. } | Change::Folder { rel, .. } => rel.split('/').next().map(String::from).into_iter().collect(),
            Change::Move { from, to, .. } => vec![of(from), of(to)],
            Change::Delete { path, .. } | Change::Restore { path, .. } | Change::Color { folder: path, .. } => vec![of(path)],
            Change::Variables { collection, .. } | Change::NewEnvironment { collection, .. } => vec![collection.clone()],
            Change::RenamePanel(rename) => vec![rename.from.collection.clone()],
            Change::Order { parent, .. } => parent.iter().map(of).collect(),
            Change::Environment(change) => vec![change.collection().to_string()],
        }
    }

    pub(crate) fn revert(&self, ws: &Workspace) -> Result<()> {
        match self {
            Change::File { rel, before, .. } => write_rel(ws, rel, before.as_deref())?,
            // Only when empty: whatever else landed in it stays.
            Change::Folder { rel, .. } => {
                if std::fs::remove_dir(ws.root().join(rel)).is_ok() {
                    bump_change_counter();
                }
            }
            Change::Move { from, to, orders, .. } => {
                if from != to {
                    ws.rename(to, from)?;
                }
                restore_orders(ws, orders);
            }
            Change::Delete { path, trash_id, orders } => {
                let id = trash_id.as_deref().ok_or_else(|| anyhow!("{path} was not deleted"))?;
                trash_entry_restore(ws, id).with_context(|| format!("couldn't restore {path}"))?;
                restore_orders(ws, orders);
            }
            Change::Restore { path, .. } => {
                move_to_trash(ws, path)?;
            }
            Change::Variables { collection, environment, before, .. } => {
                let store = CollectionEnvironments::open(ws, collection)?;
                match before {
                    Some(previous) => store.save(previous)?,
                    None => remove_environment(ws, collection, environment)?,
                }
            }
            Change::Color { folder, before, .. } => set_folder_color(ws, folder, before.as_deref())?,
            Change::RenamePanel(rename) => rename.revert(ws)?,
            Change::Order { parent, before, .. } => put_order(ws, parent.as_ref(), before.as_deref())?,
            Change::NewEnvironment { collection, environment } => remove_environment(ws, collection, &environment.name)?,
            Change::Environment(change) => change.revert(ws)?,
        }
        Ok(())
    }
}
