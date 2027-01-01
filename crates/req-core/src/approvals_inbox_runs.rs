//! Command line runs, panels and checks that wait for "Approve", for the Approvals inbox. The approvals
//! themselves are in `schedule_approvals`; nothing here changes them.

use crate::approvals_inbox::{PendingItem, PendingKind, place_of};
use crate::approvals_inbox_captures::has_store;
use crate::approvals_inbox_records::{Noted, RefusedRun};
use crate::collection_environment_store::CollectionEnvironments;
use crate::dashboard_panel_store::list_panels;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::agent_approval_defaults::ApprovalPlace;
use crate::schedule_approvals::{approval_needed, approved_plan, command_line_plan, was_approved, yes_needed};
use crate::schedule_job::JobId;
use crate::scheduled_check_store::list_checks;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::Workspace;
use anyhow::Result;

fn is_of(run: &RefusedRun, folder: &ItemPath, environment: Option<&str>) -> bool {
    same_name(&run.folder, folder.as_str()) && same_name(run.environment.as_deref().unwrap_or_default(), environment.unwrap_or_default())
}

/// Folders whose approval is out of date, or that somebody tried to run without one.
pub(crate) fn pending_runs(ws: &Workspace, collection: &str, refused: &[Noted<RefusedRun>]) -> Result<Vec<PendingItem>> {
    let mut found = Vec::new();
    if !has_store(ws, collection)? {
        return Ok(found);
    }
    let trusted = TrustedCollection::open(ws, collection)?.current()?;
    let environments = CollectionEnvironments::open(ws, collection)?.list()?;
    // The stored names have lost their case, so the folders on disk are compared with them.
    for folder in ws.folder_paths(&ItemPath::parse(collection)?)? {
        for environment in std::iter::once(None).chain(environments.iter().map(|name| Some(name.as_str()))) {
            let job = JobId::CommandLine { path: folder.as_str().to_string(), environment: environment.map(String::from) };
            let noted = refused.iter().find(|noted| is_of(&noted.what, &folder, environment));
            let outdated = was_approved(&trusted, &job)?;
            if noted.is_none() && !outdated {
                continue;
            }
            // A plan: it may run. An error: nothing in it can be run, so there is nothing to approve.
            let Ok(Err(missing)) = approved_plan(ws, &folder, environment) else { continue };
            let Ok(plan) = command_line_plan(ws, &folder, environment) else { continue };
            let (runs, why) = plan.map_or_else(|why| (false, why), |_| (true, missing));
            let kind = PendingKind::CommandLineRun { folder: folder.clone(), environment: environment.map(String::from), refused: noted.map(|noted| noted.id), outdated };
            let place = place_of(folder.as_str(), environment);
            let why = match noted {
                Some(_) => format!("The command line tried to run it and was refused: {why}."),
                None => format!("The command line may not run it any more: {why}."),
            };
            let item = PendingItem::new(kind, "Command line run".to_string(), place, why);
            found.push(match runs {
                true => item.let_through(collection, ApprovalPlace::job(&job)?, "", "The command line may run it, and what is in it, without your approval.".to_string()),
                false => PendingItem { at_ms: noted.map(|noted| noted.at_ms), times: noted.map_or(1, |noted| noted.times), ..item },
            });
        }
    }
    Ok(found)
}

fn collection_of(job: &JobId) -> Option<String> {
    Some(match job {
        JobId::Panel(id) => id.collection.clone(),
        JobId::Check(path) | JobId::CommandLine { path, .. } => ItemPath::parse(path).ok()?.collection().to_string(),
    })
}

/// Panels and checks without a yes.
pub(crate) fn pending_schedules(ws: &Workspace) -> Result<Vec<PendingItem>> {
    let panels = list_panels(ws)?.into_iter().filter_map(|(id, panel)| {
        let panel = panel.ok()?;
        let place = place_of(&panel.request, panel.environment.as_deref());
        Some((format!("Dashboard panel {}, every {} min", id.name, panel.refresh_minutes?), place, JobId::Panel(id)))
    });
    let checks = list_checks(ws)?.into_iter().map(|check| {
        let place = place_of(&check.request, check.environment.as_deref());
        (format!("Scheduled check, every {} min", check.every_minutes), place, JobId::Check(check.request))
    });
    let waiting = panels.chain(checks).filter_map(|(what, place, job)| {
        yes_needed(ws, &job)?;
        let item = |why| PendingItem::new(PendingKind::Schedule(job.clone()), what, place, why);
        Some(match approval_needed(ws, &job) {
            Some(why) => item(format!("Paused: {why}.")),
            None => item(String::new()).let_through(&collection_of(&job)?, ApprovalPlace::job(&job).ok()?, "", "It sends by itself, without your approval.".to_string()),
        })
    });
    Ok(waiting.collect())
}
