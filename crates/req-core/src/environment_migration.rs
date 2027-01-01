//! Moves the old workspace-level environments into the collections. Safe to run again: old files
//! are deleted only after every copy was read back and compared. Strictly additive: an environment
//! the trusted store already knows keeps its secrets, `production` and policy whatever the old
//! file says, since anybody may have put that file there.

use crate::caller_policy::{Access, CallerPolicy};
use crate::collection_environment_store::CollectionEnvironments;
use crate::default_environment_choice::ensure_default_environment;
use crate::environment_store::{ENVIRONMENT_SUFFIX, Environment, environment_names};
use crate::name_match::same_name;
use crate::secret_mask::SecretSet;
use crate::workspace_listing::list_children;
use crate::workspace_store::{ENVIRONMENTS_DIR, Workspace, bump_change_counter};
use anyhow::{Context, Result, anyhow, ensure};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MigrationReport {
    /// Old environments that were moved.
    pub environments: Vec<String>,
    /// Collections that received them.
    pub collections: Vec<String>,
    /// Collections left as they are because they have environments of their own.
    pub skipped: Vec<String>,
}

/// An old workspace file may have been written by anyone: it can tighten a policy, not widen it.
fn tightening(policy: CallerPolicy) -> CallerPolicy {
    let keep = |access: Option<Access>| access.filter(|a| *a != Access::Allow);
    CallerPolicy { user: keep(policy.user), chat: keep(policy.chat), mcp: keep(policy.mcp), schedule: keep(policy.schedule) }
}

/// The shape a collection environment reads back as.
fn normalized(mut env: Environment) -> Environment {
    env.policy = tightening(env.policy);
    env.variables.retain(|v| !(v.secret && v.key.trim().is_empty()));
    let effective = env.vars();
    let secrets: Vec<String> = env.variables.iter().filter(|v| v.secret).map(|v| v.key.trim().to_string()).collect();
    for index in 0..env.variables.len() {
        let key = env.variables[index].key.trim().to_string();
        if secrets.contains(&key) {
            let last = env.variables.iter().rev().find(|v| v.key.trim() == key).map(|v| v.value.clone()).unwrap_or_default();
            env.variables[index].secret = true;
            env.variables[index].value = effective.get(&key).cloned().unwrap_or(last);
        }
    }
    env
}

/// A collection that has none of `old`, neither as a file nor in the trusted store, or holds only
/// copies left by an interrupted run.
fn is_target(store: &CollectionEnvironments, old: &[Environment]) -> Result<bool> {
    for source in old {
        if !store.may_receive(source)? {
            return Ok(false);
        }
    }
    for name in store.list()? {
        let Some(source) = old.iter().find(|e| same_name(&e.name, &name)) else { return Ok(false) };
        if store.load(&name)?.variables != source.variables {
            return Ok(false);
        }
    }
    Ok(true)
}

/// One file of the old workspace-level layout.
fn load_old(folder: &Path, name: &str) -> Result<Environment> {
    let context = || format!("cannot read the old environment {name}");
    let text = std::fs::read_to_string(folder.join(format!("{name}{ENVIRONMENT_SUFFIX}"))).with_context(context)?;
    // Only the position is reported: the parser message could quote a value.
    let mut environment: Environment = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| anyhow!("{}: invalid JSON at line {}, column {}", context(), e.line(), e.column()))?;
    environment.name = name.to_string();
    Ok(environment)
}

/// Secrets that have not been moved yet. Take them before those of the vaults: a file goes only after
/// its values are there, so none is missed while the migration runs.
pub(crate) fn add_unmoved_secrets(workspace: &Workspace, set: &mut SecretSet) -> Result<()> {
    let folder = workspace.root().join(ENVIRONMENTS_DIR);
    for name in environment_names(&folder)? {
        let environment = match load_old(&folder, &name) {
            Err(error) if error.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => continue,
            other => other?,
        };
        environment.variables.iter().filter(|v| v.secret).for_each(|v| set.add(v.key.trim(), &v.value));
    }
    Ok(())
}

/// Copies each `<workspace>/environments/<name>.env.json` into every top-level collection that
/// has none; secret values go to that collection's trusted store under `data_dir`. Without a
/// collection to receive them the old files stay.
pub fn migrate_workspace_environments(workspace: &Workspace, data_dir: &Path) -> Result<MigrationReport> {
    migrate_with_preferred(workspace, data_dir, None)
}

/// `preferred` = the environment that was active before; it becomes the collections' default.
pub fn migrate_with_preferred(workspace: &Workspace, data_dir: &Path, preferred: Option<&str>) -> Result<MigrationReport> {
    let workspace = workspace.clone().with_data_dir(data_dir);
    let folder = workspace.root().join(ENVIRONMENTS_DIR);
    let names = environment_names(&folder)?;
    let mut report = MigrationReport::default();
    if names.is_empty() {
        return Ok(report);
    }
    let old = names.iter().map(|n| load_old(&folder, n).map(normalized)).collect::<Result<Vec<_>>>()?;
    for child in list_children(workspace.root(), None)?.into_iter().filter(|c| c.is_dir) {
        let collection = child.path.as_str().to_string();
        let store = CollectionEnvironments::open(&workspace, &collection)?;
        if !is_target(&store, &old)? {
            report.skipped.push(collection);
            continue;
        }
        for source in &old {
            store.save(source)?;
            let copy = CollectionEnvironments::open(&workspace, &collection)?.load(&source.name)?;
            ensure!(copy == *source, "environment {} did not read back the same in {collection}", source.name);
        }
        ensure_default_environment(&workspace, &collection, preferred)?;
        report.collections.push(collection);
    }
    if report.collections.is_empty() {
        return Ok(report);
    }
    for name in &names {
        std::fs::remove_file(folder.join(format!("{name}{ENVIRONMENT_SUFFIX}")))
            .with_context(|| format!("copied, but cannot delete the old environment {name}"))?;
    }
    // Fails, and keeps the folder, when something else is in it.
    let _ = std::fs::remove_dir(&folder);
    bump_change_counter();
    report.environments = names;
    Ok(report)
}
