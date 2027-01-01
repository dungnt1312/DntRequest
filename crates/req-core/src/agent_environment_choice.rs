//! The only place that decides the environment of an agent's call: the tool, the question about it and the check
//! after the yes all ask here, so that what is shown is what is used. What cannot be decided is an error, and
//! then nothing is sent.

use crate::api_tool_registry::ToolContext;
use crate::approvals_inbox_captures::has_store;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_settings::CollectionSettings;
use crate::mcp_call_target::both;
use crate::name_match::{fold, same_name};
use crate::workspace_store::Workspace;
use crate::shown_text::one_line;
use anyhow::{Result, anyhow};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum PanelEnvironment {
    Chosen(String),
    /// The user picked "No environment", which is not the default.
    NoneChosen,
    /// Several panels could be meant and they show these.
    Ambiguous(Vec<String>),
}

/// Ends every error about a call that has to name its environment; the agent activity log knows them by this.
pub(crate) const IN_THE_ARGUMENT: &str = "in the \"environment\" argument";

/// The call has to name its environment. Nobody is asked about such a call (`action_plan::summary_of_call`).
#[derive(Debug)]
pub(crate) struct AmbiguousEnvironment {
    collection: String,
    names: Vec<String>,
}

impl std::fmt::Display for AmbiguousEnvironment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<String> = self.names.iter().map(|name| one_line(name, 80)).collect();
        write!(f, "the open panels use different environments of {} ({}): name one {IN_THE_ARGUMENT}", one_line(&self.collection, 80), names.join(", "))
    }
}

impl std::error::Error for AmbiguousEnvironment {}

/// What the target panel shows, frozen for one call or one chat turn.
#[derive(Clone, Debug, Default)]
pub struct AgentEnvironments {
    /// By folded collection name.
    by_collection: BTreeMap<String, PanelEnvironment>,
}

impl AgentEnvironments {
    /// From what a panel remembers per collection: a name, or "" for "No environment". Two spellings of one collection
    /// that disagree, as an older version could save them, are ambiguous.
    pub fn of_choices<'a>(choices: impl IntoIterator<Item = (&'a String, &'a String)>) -> Self {
        let mut environments = Self::default();
        for (collection, name) in choices {
            let choice = if name.is_empty() { PanelEnvironment::NoneChosen } else { PanelEnvironment::Chosen(name.clone()) };
            let choice = match environments.by_collection.remove(&fold(collection)) {
                Some(other) => both(other, choice),
                None => choice,
            };
            environments.set(collection, choice);
        }
        environments
    }

    pub fn set(&mut self, collection: &str, choice: PanelEnvironment) {
        self.by_collection.insert(fold(collection), choice);
    }

    /// The folded names of the collections it says something about.
    pub(crate) fn collections(&self) -> impl Iterator<Item = &str> {
        self.by_collection.keys().map(String::as_str)
    }

    /// `None` = the panel never showed that collection.
    pub fn get(&self, collection: &str) -> Option<&PanelEnvironment> {
        self.by_collection.get(&fold(collection))
    }

    /// "the panel uses dev", when a call uses something else.
    pub(crate) fn remark(&self, collection: Option<&str>, used: Option<&str>) -> Option<String> {
        match (self.get(collection?)?, used) {
            (PanelEnvironment::Chosen(panel), Some(used)) if same_name(panel.trim(), used.trim()) => None,
            (PanelEnvironment::NoneChosen, None) => None,
            (PanelEnvironment::Chosen(panel), _) => Some(format!("the panel uses {panel}")),
            (PanelEnvironment::NoneChosen, Some(_)) => Some("the panel uses no environment".to_string()),
            (PanelEnvironment::Ambiguous(names), _) => Some(format!("the panels use {}", names.join(", "))),
        }
    }
}

/// The environment of a call that names none: the panel's, else the default of a collection the panel never
/// showed.
pub(crate) fn unnamed_environment(ws: &Workspace, environments: &AgentEnvironments, collection: &str) -> Result<Option<String>> {
    // Without `collection.json` there is no environment, and opening the store would make the file.
    let find = |name: &str| if has_store(ws, collection)? { CollectionEnvironments::open(ws, collection)?.find(name) } else { Ok(None) };
    match environments.get(collection) {
        Some(PanelEnvironment::NoneChosen) => Ok(None),
        Some(PanelEnvironment::Ambiguous(names)) => Err(AmbiguousEnvironment { collection: collection.to_string(), names: names.clone() }.into()),
        Some(PanelEnvironment::Chosen(name)) => find(name)?.map(Some).ok_or_else(|| anyhow!("environment {}, chosen in the panel for {}, no longer exists: name another one {IN_THE_ARGUMENT}", one_line(name, 80), one_line(collection, 80))),
        None if !has_store(ws, collection)? => Ok(None),
        None => CollectionSettings::load_or_create(ws, collection)?.default_environment.map_or(Ok(None), |name| find(&name)),
    }
}

/// `named` is the `environment` argument; one that does not exist is returned as given, for the gateway reports
/// and logs it.
pub(crate) fn environment_of_call(ctx: &ToolContext, collection: &str, named: Option<&str>) -> Result<Option<String>> {
    match named.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => Ok(Some(name.to_string())),
        // A collection the chat has only staged: with one environment there is nothing to choose.
        None if ctx.workspace.collection_name(collection).is_err() && ctx.agent.staged.only_environment(collection).is_some() => Ok(ctx.agent.staged.only_environment(collection)),
        None => match unnamed_environment(&ctx.workspace, &ctx.environments, collection)? {
            // The first environment of a collection becomes its default when it is applied.
            None if ctx.environments.get(collection).is_none() && has_store(&ctx.workspace, collection)? => {
                let stored = CollectionEnvironments::open(&ctx.workspace, collection)?.list()?;
                Ok(ctx.agent.staged.first_of_none(collection, &stored))
            }
            found => Ok(found),
        },
    }
}

/// `dev`, `no environment` or `production (the panel uses dev)`.
pub(crate) fn environment_with_remark(used: Option<&str>, remark: Option<&str>) -> String {
    let used = used.unwrap_or("no environment");
    remark.map_or_else(|| used.to_string(), |remark| format!("{used} ({remark})"))
}

/// `environment_with_remark` for a call of `ctx`.
pub(crate) fn environment_text(ctx: &ToolContext, collection: Option<&str>, used: Option<&str>) -> String {
    environment_with_remark(used, ctx.environments.remark(collection, used).as_deref())
}
