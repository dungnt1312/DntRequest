//! Another name for an environment, and for everything that knows it by its name: the default of the collection, its
//! panels and its scheduled checks. The yeses of the user are bound to the old name. This renews none of them;
//! `capture_approvals::rename_environment_of_user` does, for the user's own click.

use crate::agent_approval_defaults::rename_revoked_environment;
use crate::collection_environment_store::{CollectionEnvironments, ENVIRONMENT_NOT_FOUND};
use crate::collection_settings::CollectionSettings;
use crate::dashboard_panel_store::{Panel, save_panel};
use crate::environment_moves::note_environment_move;
use crate::environment_store::checked_name;
use crate::environment_use::EnvironmentUse;
use crate::name_match::same_name;
use crate::scheduled_check_store::rename_environment_in_checks;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result};

/// All of it or nothing. Schedules that change with it wait for the user again.
pub(crate) fn rename_environment(ws: &Workspace, collection: &str, from: &str, to: &str) -> Result<()> {
    let store = CollectionEnvironments::open(ws, collection)?;
    let from = store.find(from)?.with_context(|| format!("{ENVIRONMENT_NOT_FOUND}: {from}"))?;
    let to = checked_name(to)?;
    let used = EnvironmentUse::of(ws, collection, &from)?;
    let is_default = CollectionSettings::load_or_create(ws, collection)?.default_environment.is_some_and(|name| same_name(&name, &from));
    let follow = |from: &str, to: &str| {
        rename_revoked_environment(ws, collection, from, to)?;
        for (id, panel) in &used.panels {
            save_panel(ws, id, &Panel { environment: Some(to.to_string()), ..panel.clone() })?;
        }
        if !used.checks.is_empty() {
            rename_environment_in_checks(ws, collection, from, to)?;
        }
        if is_default {
            CollectionSettings::update(ws, collection, |settings| settings.default_environment = Some(to.to_string()))?;
        }
        anyhow::Ok(())
    };
    store.rename(&from, &to)?;
    if let Err(error) = follow(&from, &to) {
        // Best effort: the first error is the one to report.
        let _ = follow(&to, &from);
        store.rename(&to, &from).context("a panel or check could not be changed, and the environment could not get its old name back")?;
        return Err(error.context(format!("a panel or check that uses {from} could not be changed, so the environment keeps its name")));
    }
    note_environment_move(ws, collection, &from, Some(&to));
    Ok(())
}
