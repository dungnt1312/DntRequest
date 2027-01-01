//! Which panels and scheduled checks name an environment. They keep its name, not the environment, so a rename has to
//! change them too, and without it they cannot run.

use crate::action_summary::{counted, name_list};
use crate::dashboard_panel_store::{Panel, PanelRef, list_panels};
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::scheduled_check_store::{ScheduledCheck, list_checks};
use crate::workspace_store::Workspace;
use anyhow::Result;

#[derive(Clone, Default)]
pub(crate) struct EnvironmentUse {
    pub panels: Vec<(PanelRef, Panel)>,
    pub checks: Vec<ScheduledCheck>,
}

impl EnvironmentUse {
    /// A panel or list that cannot be read is not among them: it does not run either.
    pub fn of(ws: &Workspace, collection: &str, environment: &str) -> Result<Self> {
        let names_it = |name: &Option<String>| name.as_deref().is_some_and(|name| same_name(name, environment));
        let panels = list_panels(ws)?.into_iter().filter(|(id, _)| same_name(&id.collection, collection)).filter_map(|(id, panel)| Some((id, panel.ok()?)));
        let here = |check: &ScheduledCheck| ItemPath::parse(&check.request).is_ok_and(|path| same_name(path.collection(), collection));
        Ok(Self { panels: panels.filter(|(_, panel)| names_it(&panel.environment)).collect(), checks: list_checks(ws)?.into_iter().filter(|check| here(check) && names_it(&check.environment)).collect() })
    }

    /// "2 panels (orders, users), 1 scheduled check (shop/list)"; `None` = nothing.
    pub fn text(&self) -> Option<String> {
        let part = |names: Vec<&str>, one: &str| (!names.is_empty()).then(|| format!("{} ({})", counted(names.len(), one), name_list(names)));
        let parts = [part(self.panels.iter().map(|(id, _)| id.name.as_str()).collect(), "panel"), part(self.checks.iter().map(|check| check.request.as_str()).collect(), "scheduled check")];
        let said: Vec<String> = parts.into_iter().flatten().collect();
        (!said.is_empty()).then(|| said.join(", "))
    }
}
