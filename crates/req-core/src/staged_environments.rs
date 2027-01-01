//! What the chat has staged for environments and the user has not applied yet. Kept in memory only: the chat's own later
//! calls see it on top of the stored environments, by the rules a write of an agent has. A secret that exists, with a
//! value or without, never gets another one before the user applied that.

use crate::chat_change::Change;
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_variable_write::apply_checked;
use crate::environment_change::EnvironmentChange;
use crate::environment_store::{EnvVar, Environment, checked_name};
use crate::name_match::same_name;
use crate::secret_mask::SecretSet;
use crate::variable_edit::VariableEdit;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

#[derive(Clone)]
enum Step {
    /// Those of one call.
    Variables(Vec<VariableEdit>),
    New { variables: Vec<EnvVar>, production: bool },
}

#[derive(Clone)]
struct Staged {
    collection: String,
    environment: String,
    step: Step,
}

#[derive(Default)]
struct Waiting {
    /// In the order they were staged.
    steps: Vec<Staged>,
    /// (collection, old name, new name). Nothing sees the new name before it is applied.
    renames: Vec<(String, String, String)>,
    /// (collection, name), the last one counts. Calls go on with the stored default until it is applied.
    defaults: Vec<(String, String)>,
}

/// Holds secret values.
#[derive(Clone, Default)]
pub(crate) struct StagedEnvironments(Arc<Waiting>);

impl fmt::Debug for StagedEnvironments {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StagedEnvironments({})", self.0.steps.len())
    }
}

/// Whether `collection` is in the chat's review copy `definitions` and not in the workspace: it has no trusted store, so
/// no allowed host, no approval and no file, and nothing about it is written down.
pub(crate) fn is_only_staged(ws: &Workspace, definitions: Option<&Workspace>, collection: Option<&str>) -> bool {
    let (Some(definitions), Some(collection)) = (definitions, collection) else { return false };
    ws.collection_name(collection).is_err() && definitions.collection_name(collection).is_ok()
}

/// The environment as it is stored; of one that is not there, what applying would start from: its secrets and policy in
/// the vault, if there are any.
fn stored(ws: &Workspace, collection: &str, name: &str) -> Result<Environment> {
    let name = checked_name(name)?;
    if ws.collection_name(collection).is_err() {
        return Ok(Environment { name, ..Default::default() });
    }
    let store = CollectionEnvironments::open(ws, collection)?;
    match store.find(&name)? {
        Some(found) => store.load(&found),
        None => store.merged(&name, Vec::new()),
    }
}

/// Those the user has. One without a value counts: the user may have left it empty on purpose.
fn secrets_of(environment: &Environment) -> BTreeSet<String> {
    environment.variables.iter().filter(|v| v.secret).map(|v| v.key.trim().to_string()).collect()
}

impl StagedEnvironments {
    pub fn of<'a>(changes: impl Iterator<Item = &'a Change>) -> Self {
        let mut waiting = Waiting::default();
        for change in changes {
            match change {
                Change::Variables { collection, environment, edits, .. } => waiting.steps.push(Staged { collection: collection.clone(), environment: environment.trim().to_string(), step: Step::Variables(edits.clone()) }),
                Change::NewEnvironment { collection, environment } => {
                    let step = Step::New { variables: environment.variables.clone(), production: environment.production };
                    waiting.steps.push(Staged { collection: collection.clone(), environment: environment.name.clone(), step });
                }
                Change::Environment(EnvironmentChange::Rename { collection, from, to }) => waiting.renames.push((collection.clone(), from.clone(), to.clone())),
                Change::Environment(EnvironmentChange::Default { collection, after, .. }) => waiting.defaults.push((collection.clone(), after.clone())),
                _ => {}
            }
        }
        Self(Arc::new(waiting))
    }

    /// The environment that becomes the default when what waits is applied.
    pub fn default_of(&self, collection: &str) -> Option<&str> {
        self.0.defaults.iter().rev().find(|(of, _)| same_name(of, collection)).map(|(_, name)| name.as_str())
    }

    /// Fails while another name of an environment of `collection` waits: what is staged behind it could be about the old
    /// name or the new one.
    pub fn ensure_no_rename_waits(&self, collection: &str) -> Result<()> {
        match self.0.renames.iter().find(|(of, ..)| same_name(of, collection)) {
            Some((_, from, to)) => bail!("environment {from} of {collection} gets the name {to} when the user applies that change; until the user has applied or discarded it, nothing that names an environment of {collection} can be changed"),
            None => Ok(()),
        }
    }

    /// Fails while anything about the environments of `collection` waits, for a change that is about all of them.
    pub fn ensure_none_waits(&self, collection: &str) -> Result<()> {
        self.ensure_no_rename_waits(collection)?;
        let waits = self.in_collection(collection).next().is_some() || self.default_of(collection).is_some();
        ensure!(!waits, "changes of the environments of {collection} wait for the user's review; this is possible after the user applied or discarded them");
        Ok(())
    }

    fn in_collection<'a>(&'a self, collection: &'a str) -> impl Iterator<Item = &'a Staged> {
        self.0.steps.iter().filter(move |staged| same_name(&staged.collection, collection))
    }

    /// The name of a staged environment as it was first written.
    pub fn name_of(&self, collection: &str, name: &str) -> Option<String> {
        self.in_collection(collection).find(|staged| same_name(&staged.environment, name.trim())).map(|staged| staged.environment.clone())
    }

    /// `stored` and the environments that applying would add.
    pub fn names(&self, collection: &str, mut stored: Vec<String>) -> Vec<String> {
        for staged in self.in_collection(collection) {
            if !stored.iter().any(|name| same_name(name, &staged.environment)) {
                stored.push(staged.environment.clone());
            }
        }
        stored
    }

    /// The staged environment of a collection that has just one.
    pub fn only_environment(&self, collection: &str) -> Option<String> {
        let mut names = self.names(collection, Vec::new());
        if names.len() == 1 { names.pop() } else { None }
    }

    /// The staged environment that is the default once it is applied, for a collection without any (`stored`).
    pub fn first_of_none(&self, collection: &str, stored: &[String]) -> Option<String> {
        self.in_collection(collection).next().filter(|_| stored.is_empty()).map(|staged| staged.environment.clone())
    }

    /// `None` when nothing is staged for it: then the stored one counts.
    pub fn environment(&self, ws: &Workspace, collection: &str, name: &str) -> Result<Option<Environment>> {
        if self.name_of(collection, name).is_none() {
            return Ok(None);
        }
        let mut environment = stored(ws, collection, name)?;
        let kept = secrets_of(&environment);
        for staged in self.in_collection(collection).filter(|staged| same_name(&staged.environment, name.trim())) {
            match &staged.step {
                Step::Variables(edits) => {
                    // A call that cannot be applied has no effect here either, as a whole.
                    let mut applied = environment.variables.clone();
                    if edits.iter().try_for_each(|edit| apply_checked(&mut applied, edit)).is_ok() {
                        edits.iter().filter(|edit| !kept.contains(&edit.key)).for_each(|edit| edit.apply(&mut environment.variables));
                    }
                }
                Step::New { variables, production } => {
                    environment.production |= *production;
                    let known: BTreeSet<String> = environment.variables.iter().map(|v| v.key.trim().to_string()).collect();
                    environment.variables.extend(variables.iter().filter(|v| !known.contains(v.key.trim())).cloned());
                }
            }
        }
        Ok(Some(environment))
    }

    /// Fails when the writes of one call could not be applied. Returns those to a secret that is stored: they have no
    /// effect yet.
    pub fn check<'a>(&self, ws: &Workspace, collection: &str, name: &str, edits: &'a [VariableEdit]) -> Result<Vec<&'a str>> {
        let stored = stored(ws, collection, name)?;
        let kept = secrets_of(&stored);
        let mut environment = self.environment(ws, collection, name)?.unwrap_or(stored);
        edits.iter().try_for_each(|edit| apply_checked(&mut environment.variables, edit))?;
        Ok(edits.iter().map(|edit| edit.key.as_str()).filter(|key| kept.contains(*key)).collect())
    }

    /// Whether the environment is staged and not stored: no cookie is kept for it.
    pub fn is_new(&self, ws: &Workspace, collection: &str, name: &str) -> Result<bool> {
        Ok(self.name_of(collection, name).is_some() && CollectionEnvironments::open(ws, collection)?.find(name)?.is_none())
    }

    /// The staged or else the stored environment of a send.
    pub fn load(&self, ws: &Workspace, collection: &str, name: &str) -> Result<Environment> {
        match self.environment(ws, collection, name)? {
            Some(environment) => Ok(environment),
            None => CollectionEnvironments::open(ws, collection)?.load(name),
        }
    }

    /// The one of a collection that `is_only_staged`.
    pub fn load_only_staged(&self, ws: &Workspace, collection: &str, name: &str) -> Result<Environment> {
        self.environment(ws, collection, name)?.with_context(|| format!("environment not found: {name} (collection {collection} is staged and not applied yet; only environments staged with it can be used)"))
    }

    /// Everything staged as a secret, also what a send does not use.
    pub fn add_secrets(&self, mask: &mut SecretSet) {
        for staged in &self.0.steps {
            match &staged.step {
                Step::Variables(edits) => edits.iter().filter(|edit| edit.secret != Some(false)).for_each(|edit| mask.add(&edit.key, edit.value.as_deref().unwrap_or_default())),
                Step::New { variables, .. } => variables.iter().filter(|v| v.secret && !v.key.trim().is_empty()).for_each(|v| mask.add(v.key.trim(), &v.value)),
            }
        }
    }
}
