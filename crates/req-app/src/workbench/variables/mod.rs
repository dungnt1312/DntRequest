//! `{{variables}}` in the editor: which names the selected environment has, the chips drawn in the
//! inputs, the hover card and the `{{` autocomplete. Secret values are not kept here at all.

mod autocomplete;
mod chips;
mod header_suggestions;
mod hover_card;
mod suggestion_list;

pub(crate) use autocomplete::{Suggest, SuggestRole, SuggestTarget};
pub(crate) use hover_card::HoverCard;

/// Turns the `{{variables}}` of an input into chips.
pub(crate) use chips::decorate_input as decorate;

use req_core::collection_environment_store::CollectionEnvironments;
use req_core::dynamic_values::is_dynamic;
use req_core::environment_store::{VarMap, VariableSource};
use req_core::folder_settings::Inherited;
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;
use std::collections::BTreeMap;

/// The variables of the environment selected for the active tab's collection.
#[derive(Default)]
pub(crate) struct VarView {
    pub collection: Option<String>,
    pub environment: Option<String>,
    /// Name → value; `None` = secret (the value is dropped on load).
    pub vars: BTreeMap<String, Option<String>>,
    /// Those of them whose value a command gives; `true` = it is set on this computer.
    pub commands: BTreeMap<String, bool>,
    /// What the active request takes from its folders, or why that cannot be read.
    pub inherited: Inherited,
    pub inherit_error: Option<String>,
}

impl VarView {
    pub fn load(workspace: Option<&Workspace>, collection: Option<String>, environment: Option<String>, path: Option<&ItemPath>) -> Self {
        let (mut vars, mut commands) = (BTreeMap::new(), BTreeMap::new());
        if let (Some(ws), Some(collection), Some(name)) = (workspace, &collection, &environment)
            && let Ok((loaded, set)) = CollectionEnvironments::open(ws, collection).and_then(|store| Ok((store.load(name)?, store.commands_set(name)?)))
        {
            for var in loaded.variables.into_iter().filter(|v| v.enabled && !v.key.trim().is_empty()) {
                if var.source == VariableSource::Command {
                    commands.insert(var.key.trim().to_string(), set.contains(var.key.trim()));
                }
                vars.insert(var.key.trim().to_string(), (!var.secret).then_some(var.value));
            }
        }
        let (inherited, inherit_error) = match workspace.zip(path).map(|(ws, path)| Inherited::of_request(ws, path)) {
            Some(Ok(inherited)) => (inherited, None),
            Some(Err(err)) => (Inherited::default(), Some(format!("{err:#}"))),
            None => Default::default(),
        };
        // As in a send: a folder's variable takes the place of the environment's, secret or not.
        for var in &inherited.variables {
            commands.remove(var.value.key.trim());
            vars.insert(var.value.key.trim().to_string(), Some(var.value.value.clone()));
        }
        Self { collection, environment, vars, commands, inherited, inherit_error }
    }

    /// The folder a variable comes from, when it is not the environment's.
    pub fn folder_of(&self, name: &str) -> Option<&str> {
        self.inherited.variables.iter().find(|v| v.value.key.trim() == name).map(|v| v.folder.as_str())
    }

    pub fn knows(&self, name: &str) -> bool {
        self.vars.contains_key(name) || is_dynamic(name)
    }

    /// Non-secret variables only: what previews are filled from.
    pub fn public(&self) -> VarMap {
        self.vars.iter().filter_map(|(k, v)| v.clone().map(|v| (k.clone(), v))).collect()
    }
}
