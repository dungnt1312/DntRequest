//! Another name for a panel, as a change an agent makes: the user's yes and the points collected so far go along. Whether the
//! yes still counts is decided by what it was given to, so a rename that changes something else as well waits again.

use crate::api_tool_dashboard::{panel_arg, planned_panel};
use crate::api_tool_registry::{ToolContext, optional_str, required_str};
use crate::chat_change::{Change, read_rel};
use crate::chat_change_capture::panel_rel;
use crate::dashboard_panel_store::{Panel, PanelRef, load_panel, rename_panel, save_panel};
use crate::name_match::same_name;
use crate::project_ref::ProjectKey;
use crate::request_log_store::RequestLog;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct PanelRename {
    pub from: PanelRef,
    pub to: PanelRef,
    /// The file as it was.
    pub before: String,
    /// `None` = nothing but the name changes.
    pub after: Option<Panel>,
    /// Has the points, under the name of the panel.
    log: Option<Arc<RequestLog>>,
}

/// `None`: the call renames nothing.
pub(crate) fn planned_rename(ctx: &ToolContext, args: &Value) -> Result<Option<PanelRename>> {
    let Some(from) = optional_str(args, "rename_from")?.filter(|name| !name.trim().is_empty()) else { return Ok(None) };
    let (from, to) = (PanelRef::new(required_str(args, "collection")?, from)?, panel_arg(args)?);
    let old = load_panel(&ctx.workspace, &from)?;
    let before = read_rel(&ctx.workspace, &panel_rel(&from)).with_context(|| format!("cannot read panel {}", from.key()))?;
    let taken = !same_name(&from.name, &to.name) && read_rel(&ctx.workspace, &panel_rel(&to)).is_some();
    ensure!(!taken, "a panel named \"{}\" already exists", to.name);
    let after = if changes_only_the_name(args) { None } else { Some(planned_panel(ctx, args)?.1).filter(|panel| *panel != old) };
    Ok(Some(PanelRename { from, to, before, after, log: ctx.log.clone() }))
}

/// Whether the call gives a panel that uses no environment another name and does nothing else.
pub(crate) fn renames_without_environment(ws: &Workspace, args: &Value) -> bool {
    let from = args["rename_from"].as_str().zip(args["collection"].as_str()).filter(|_| changes_only_the_name(args));
    let panel = from.and_then(|(from, collection)| load_panel(ws, &PanelRef::new(collection, from).ok()?).ok());
    panel.is_some_and(|panel| panel.environment.is_none())
}

fn changes_only_the_name(args: &Value) -> bool {
    args.as_object().into_iter().flatten().all(|(key, value)| value.is_null() || matches!(key.as_str(), "collection" | "name" | "rename_from"))
}

impl PanelRename {
    pub fn change(self) -> Change {
        Change::RenamePanel(Box::new(self))
    }

    /// The panel as it is afterwards.
    pub fn panel(&self, ws: &Workspace) -> Result<Panel> {
        self.after.clone().map_or_else(|| load_panel(ws, &self.to), Ok)
    }

    pub fn check_applicable(&self, ws: &Workspace) -> Result<()> {
        ensure!(read_rel(ws, &panel_rel(&self.from)).as_ref() == Some(&self.before), "panel {} was changed since the AI proposed this", self.from.key());
        Ok(())
    }

    pub fn check_revertible(&self, ws: &Workspace) -> Result<()> {
        let written = self.after.as_ref().map(serde_json::to_string_pretty).transpose()?;
        ensure!(read_rel(ws, &panel_rel(&self.to)).as_ref() == Some(written.as_ref().unwrap_or(&self.before)), "panel {} was changed since", self.to.key());
        let taken = !same_name(&self.from.name, &self.to.name) && read_rel(ws, &panel_rel(&self.from)).is_some();
        ensure!(!taken, "the name {} is taken again", self.from.key());
        Ok(())
    }

    pub fn apply(&self, ws: &Workspace) -> Result<()> {
        rename_panel(ws, &self.from, &self.to.name)?;
        if let Some(panel) = &self.after
            && let Err(error) = save_panel(ws, &self.to, panel)
        {
            // Best effort: the first error is the one to report.
            let _ = rename_panel(ws, &self.to, &self.from.name);
            return Err(error);
        }
        self.move_points(ws, &self.from, &self.to);
        Ok(())
    }

    pub fn revert(&self, ws: &Workspace) -> Result<()> {
        if self.after.is_some() {
            save_panel(ws, &self.to, &serde_json::from_str(self.before.trim_start_matches('\u{feff}'))?)?;
        }
        rename_panel(ws, &self.to, &self.from.name)?;
        self.move_points(ws, &self.to, &self.from);
        Ok(())
    }

    /// Of the review copy of the chat there are none.
    fn move_points(&self, ws: &Workspace, from: &PanelRef, to: &PanelRef) {
        if let Some(log) = &self.log
            && let Err(error) = log.move_samples(&ProjectKey::of(ws), &from.key(), &to.key())
        {
            // The panel has its name; reporting that as failed over old points would mislead.
            crate::error_log::note_error("the points of a renamed panel stayed behind", error.as_ref());
        }
    }
}
