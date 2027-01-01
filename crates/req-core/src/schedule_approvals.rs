//! Which scheduled jobs the user said yes to. Panels and checks are workspace files, so anyone who
//! can write a file (a copied workspace, an agent) can define one; a job runs by itself only when
//! the trusted store holds an approval for exactly this panel or check and everything that shapes
//! what it sends (`schedule_fingerprint`). Any change pauses it until the user approves again. `prepare_approval` and
//! `commit` are for the UI; no tool calls them.

use crate::agent_approval_defaults::{ApprovalPlace, forget_revoked};
use crate::approvals_inbox_records::{note_refused_run, note_run_once};
use crate::approved_run_request::{oauth_of, read_with_fingerprint};
use crate::caller_policy::{Access, Caller};
use crate::capture_approvals::{confirm_keys, planned_keys};
use crate::collection_environment_store::CollectionEnvironments;
use crate::collection_run_approval::run_question;
use crate::collection_run_plan::PlannedRequest;
use crate::dashboard_panel_store::{PanelRef, load_panel};
use crate::environment_store::Environment;
use crate::item_path::ItemPath;
use crate::name_match::fold;
use crate::schedule_fingerprint::combined;
use crate::schedule_job::JobId;
use crate::scheduled_check_store::find_check;
use crate::secret_vault::VaultData;
use crate::send_gateway::{QuestionPurpose, SendContext, SendQuestion};
use crate::send_gateway_policy::question_for;
use crate::trusted_collection_store::TrustedCollection;
use crate::workspace_store::{Workspace, bump_change_counter};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const NEVER_APPROVED: &str = "not approved yet";
const CHANGED: &str = "the request, its folder settings, files, certificate or destination changed since you approved it";

/// Part of the vault.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ApprovedJob {
    pub environment: Option<String>,
    pub every_minutes: u32,
    /// See `schedule_fingerprint`.
    pub fingerprint: String,
}

/// A job with its requests, their folder settings and its environment as read once: what is checked is what is sent.
pub(crate) struct LoadedJob {
    /// The request, or the folder that is run.
    pub target: ItemPath,
    pub folder: bool,
    /// One, or for a folder all of its requests in the order they run.
    pub requests: Vec<PlannedRequest>,
    pub environment: Option<String>,
    /// Its content, secrets included: hence no `Debug`. Goes into `SendContext::checked_environment`.
    pub variables: Option<Environment>,
    /// `None` = it runs only when the user says so.
    pub every_minutes: Option<u32>,
    fingerprint: String,
}

/// Key inside the collection's store; the collection itself may be renamed.
fn store_key(job: &JobId) -> Result<(String, String)> {
    Ok(match job {
        JobId::Panel(id) => (id.collection.clone(), format!("panel:{}", fold(&id.name))),
        JobId::Check(request) => {
            let path = ItemPath::parse(request)?;
            let inside = path.parts().skip(1).collect::<Vec<_>>().join("/");
            (path.collection().to_string(), format!("check:{}", fold(&inside)))
        }
        JobId::CommandLine { path, environment } => {
            let path = ItemPath::parse(path)?;
            let inside = path.parts().skip(1).collect::<Vec<_>>().join("/");
            // `/` is in no name of an environment, so two keys never meet.
            (path.collection().to_string(), format!("cli:{}/{}", fold(environment.as_deref().unwrap_or_default()), fold(&inside)))
        }
    })
}

/// What an approval is about, whether or not it still counts.
pub(crate) struct ApprovedPlace {
    /// Else a panel or a check.
    pub command_line: bool,
    pub environment: Option<String>,
    /// Folded path of the request or folder.
    pub path: String,
}

pub(crate) fn approved_places(ws: &Workspace, collection: &str, data: &VaultData) -> Vec<ApprovedPlace> {
    let inside = |rest: &str| if rest.is_empty() { fold(collection) } else { format!("{}/{rest}", fold(collection)) };
    let place = |(key, approved): (&String, &ApprovedJob)| {
        // See `store_key`.
        let (kind, rest) = key.split_once(':')?;
        let path = match kind {
            "panel" => fold(&load_panel(ws, &PanelRef::new(collection, rest).ok()?).ok()?.request),
            "check" => inside(rest),
            _ => inside(rest.split_once('/')?.1),
        };
        Some(ApprovedPlace { command_line: kind == "cli", environment: approved.environment.clone(), path })
    };
    data.schedules.iter().filter_map(place).collect()
}

pub(crate) fn load_job(ws: &Workspace, job: &JobId) -> Result<LoadedJob> {
    let (request, folder, environment, every_minutes, definition) = match job {
        JobId::Panel(id) => {
            let panel = load_panel(ws, id)?;
            let definition = serde_json::to_vec(&panel)?;
            (panel.request, false, panel.environment, panel.refresh_minutes, definition)
        }
        JobId::Check(request) => {
            let check = find_check(ws, &ItemPath::parse(request)?).context("the check no longer exists")?;
            let definition = serde_json::to_vec(&check)?;
            (check.request, check.folder, check.environment, Some(check.every_minutes), definition)
        }
        JobId::CommandLine { path, environment } => (path.clone(), true, environment.clone(), Some(0), b"command line".to_vec()),
    };
    let target = ItemPath::parse(&request)?;
    ensure!(!ws.is_websocket(&target), "{target} is a WebSocket; only the user can open one, so it cannot run by itself");
    let paths = if folder { ws.request_paths_in(&target)? } else { vec![target.clone()] };
    ensure!(!paths.is_empty(), "there is no request to run in {target}");
    let variables = environment.as_ref().map(|name| CollectionEnvironments::open(ws, target.collection())?.load(name)).transpose()?;
    let oauth = oauth_of(ws, target.collection(), environment.as_deref())?;
    let (mut requests, mut fingerprints) = (Vec::new(), Vec::new());
    for path in paths {
        let (request, fingerprint) = read_with_fingerprint(ws, &path, &definition, variables.as_ref(), oauth.as_ref())?;
        fingerprints.push((path.as_str().to_string(), fingerprint));
        requests.push(request);
    }
    // A folder: which requests, in which order, and everything about each of them.
    let fingerprint = if folder { combined(&target, &fingerprints)? } else { fingerprints.remove(0).1 };
    Ok(LoadedJob { target, folder, requests, environment, variables, every_minutes, fingerprint })
}

/// Whether the setting "Agent approvals" lets `job` run without a yes, and if so why the environment does not all the same.
fn let_through(ws: &Workspace, job: &JobId, environment: Option<&str>) -> Result<Option<Result<(), String>>> {
    let trusted = TrustedCollection::open(ws, &store_key(job)?.0)?;
    if !trusted.approval_defaults().let_through(&ApprovalPlace::job(job)?) {
        return Ok(None);
    }
    Ok(Some(match environment.map(|name| (name, trusted.environment_policy(name))) {
        Some((name, (production, policy))) if policy.access(Caller::Schedule, production) != Access::Allow => Err(no_schedules(name)),
        _ => Ok(()),
    }))
}

fn no_schedules(environment: &str) -> String {
    format!("environment \"{environment}\" does not let schedules send. Set Schedules to Allow for it first: settings of the collection > Access > Who can send")
}

/// Why the loaded job may not run by itself; `None` = the user approved it as it is, or the setting lets it run.
pub(crate) fn pause_reason(ws: &Workspace, job: &JobId, loaded: &LoadedJob) -> Result<Option<String>> {
    let Some(missing) = missing_yes(ws, job, loaded)? else { return Ok(None) };
    Ok(match let_through(ws, job, loaded.environment.as_deref())? {
        None => Some(missing),
        Some(may) => may.err(),
    })
}

/// Why there is no yes to the loaded job as it is; `None` = there is one.
fn missing_yes(ws: &Workspace, job: &JobId, loaded: &LoadedJob) -> Result<Option<String>> {
    let (collection, key) = store_key(job)?;
    let trusted = TrustedCollection::open(ws, &collection)?;
    Ok(match trusted.current()?.schedules.get(&key) {
        None => Some(NEVER_APPROVED.to_string()),
        Some(approved) if approved.fingerprint != loaded.fingerprint || Some(approved.every_minutes) != loaded.every_minutes => Some(CHANGED.to_string()),
        Some(_) => None,
    })
}

/// `pause_reason` for the job as it is on disk; one that cannot be read or checked waits as well.
pub fn approval_needed(ws: &Workspace, job: &JobId) -> Option<String> {
    load_job(ws, job).and_then(|loaded| pause_reason(ws, job, &loaded)).unwrap_or_else(|error| Some(format!("{error:#}")))
}

/// The same without the setting: what the vault says.
pub(crate) fn yes_needed(ws: &Workspace, job: &JobId) -> Option<String> {
    load_job(ws, job).and_then(|loaded| missing_yes(ws, job, &loaded)).unwrap_or_else(|error| Some(format!("{error:#}")))
}

/// The question for the user and what a yes stores.
pub struct PreparedApproval {
    pub question: SendQuestion,
    collection: String,
    key: String,
    place: ApprovalPlace,
    approved: ApprovedJob,
    /// The question lists them, so the yes covers them (`capture_approvals`).
    captures: Vec<String>,
}

/// Fails with the reason to show when the job could not run even with a yes.
pub fn prepare_approval(ws: &Workspace, job: &JobId) -> Result<PreparedApproval> {
    approval_of(ws, job, load_job(ws, job)?)
}

pub(crate) fn approval_of(ws: &Workspace, job: &JobId, loaded: LoadedJob) -> Result<PreparedApproval> {
    let every_minutes = loaded.every_minutes.context("this panel has no refresh interval, so there is nothing to approve")?;
    let (collection, key) = store_key(job)?;
    let environment = loaded.environment.as_deref();
    if let Some(name) = environment {
        let (production, policy) = TrustedCollection::open(ws, &collection)?.environment_policy(name);
        ensure!(policy.access(Caller::Schedule, production) == Access::Allow, "{}.", no_schedules(name));
    }
    let shown = loaded.requests.iter().filter(|planned| !loaded.folder || !planned.doc.run.skip);
    let captures = planned_keys(shown.map(|planned| (&planned.doc, &planned.inherited)), loaded.variables.as_ref());
    // The user reads the addresses that the fingerprint is made of.
    let mut ctx = SendContext::new(ws.clone(), Arc::new(|_| false));
    ctx.checked_environment = loaded.variables.clone();
    let question = if loaded.folder {
        // Requests marked "Skip in runs" are not shown: unmarking one changes the fingerprint.
        let selected: Vec<&PlannedRequest> = loaded.requests.iter().filter(|planned| !planned.doc.run.skip).collect();
        ensure!(!selected.is_empty(), "every request of the folder is marked \"Skip in runs\"");
        let question = run_question(&ctx, &loaded.target, &selected, environment, Caller::Schedule, 1, Some(every_minutes))?.question;
        // Nobody can be asked again later, so every destination has to be known now.
        if let QuestionPurpose::Run { requests, .. } = &question.purpose
            && let Some((path, problem)) = requests.iter().find_map(|line| Some((&line.path, line.problem.as_ref()?)))
        {
            bail!("{path} cannot be approved: {problem}");
        }
        question
    } else {
        let planned = loaded.requests.first().context("the job names no request")?;
        question_for(&ctx, planned, environment, Caller::Schedule, QuestionPurpose::Schedule { every_minutes })?
    };
    let place = ApprovalPlace::job(job)?;
    let approved = ApprovedJob { environment: loaded.environment.clone(), every_minutes, fingerprint: loaded.fingerprint };
    Ok(PreparedApproval { question, collection, key, place, approved, captures })
}

impl PreparedApproval {
    /// Stores the yes for what was shown; a job changed meanwhile stays paused.
    pub fn commit(self, ws: &Workspace) -> Result<()> {
        change(ws, &self.collection, |data| {
            data.schedules.insert(self.key, self.approved);
            confirm_keys(data, self.captures);
            forget_revoked(&mut data.revoked_defaults, &self.place);
        })
    }
}

fn change(ws: &Workspace, collection: &str, edit: impl FnOnce(&mut VaultData)) -> Result<()> {
    TrustedCollection::open(ws, collection)?.update(edit)?;
    bump_change_counter();
    Ok(())
}

/// Whether there is a yes to the job at all, up to date or not.
pub(crate) fn was_approved(trusted: &VaultData, job: &JobId) -> Result<bool> {
    Ok(trusted.schedules.contains_key(&store_key(job)?.1))
}

/// `approved_plan`, or what the setting "Agent approvals" lets run. `true` = without a yes.
fn plan_that_may_run(ws: &Workspace, path: &ItemPath, environment: Option<&str>) -> Result<Result<(LoadedJob, bool), String>> {
    let why = match approved_plan(ws, path, environment)? {
        Ok(plan) => return Ok(Ok((plan, false))),
        Err(why) => why,
    };
    let job = JobId::CommandLine { path: path.as_str().to_string(), environment: environment.map(String::from) };
    Ok(match let_through(ws, &job, environment)? {
        None => Err(why),
        Some(Err(why)) => Err(why),
        Some(Ok(())) => Ok((load_job(ws, &job)?, true)),
    })
}

pub(crate) fn command_line_plan(ws: &Workspace, path: &ItemPath, environment: Option<&str>) -> Result<Result<LoadedJob, String>> {
    Ok(plan_that_may_run(ws, path, environment)?.map(|(plan, _)| plan))
}

/// What a command line run of `path` sends, when the user approved this folder or one above it, with
/// this environment and as it is now; else why not. What is returned is what was checked, so it is what
/// may be sent.
pub(crate) fn approved_plan(ws: &Workspace, path: &ItemPath, environment: Option<&str>) -> Result<Result<LoadedJob, String>> {
    let mut why = NEVER_APPROVED.to_string();
    let mut folder = Some(path.clone());
    while let Some(at) = folder {
        let job = JobId::CommandLine { path: at.as_str().to_string(), environment: environment.map(String::from) };
        let mut loaded = load_job(ws, &job)?;
        match missing_yes(ws, &job, &loaded)? {
            None => {
                loaded.requests.retain(|planned| planned.path.as_str().strip_prefix(path.as_str()).is_some_and(|rest| rest.starts_with('/')));
                return Ok(Ok(loaded));
            }
            // The nearest one that was approved once explains it best.
            Some(reason) if why == NEVER_APPROVED => why = reason,
            Some(_) => {}
        }
        folder = at.parent();
    }
    Ok(Err(why))
}

/// `command_line_plan` for the command line itself: a refusal is noted for the Approvals inbox.
pub(crate) fn approved_command_line_plan(ws: &Workspace, path: &ItemPath, environment: Option<&str>) -> Result<LoadedJob> {
    let why = match plan_that_may_run(ws, path, environment)? {
        Ok((plan, by_setting)) => {
            if by_setting {
                // For the row in Approvals.
                note_run_once(ws, path.as_str(), environment)?;
            }
            return Ok(plan);
        }
        Err(why) => why,
    };
    let unnoted = note_refused_run(ws, path.as_str(), environment).err().map(|error| format!(" (It is not listed under Approvals: {error:#})")).unwrap_or_default();
    let environment = environment.map_or_else(|| "no environment".to_string(), |name| format!("environment \"{name}\""));
    bail!("Not approved: {path} with {environment} may not run from the command line: {why}. Open the folder in the app, choose this environment, and press \"Approve for command line\" in its Run tab.{unnoted}")
}

/// The user removed the job: the same file put back later starts without a yes.
pub(crate) fn forget_approval(ws: &Workspace, job: &JobId) -> Result<()> {
    let (collection, key) = store_key(job)?;
    change(ws, &collection, |data| {
        data.schedules.remove(&key);
    })
}

/// The user does not want to renew an approval that no longer counts. One that does (again) stays.
pub(crate) fn forget_outdated_approval(ws: &Workspace, job: &JobId) -> Result<()> {
    ensure!(yes_needed(ws, job).is_some(), "this is approved as it is now, so the approval was kept. Look at it again.");
    forget_approval(ws, job)
}

/// The user renamed the panel.
pub(crate) fn move_approval(ws: &Workspace, from: &JobId, to: &JobId) -> Result<()> {
    let ((collection, old), (_, new)) = (store_key(from)?, store_key(to)?);
    change(ws, &collection, |data| {
        if let Some(approved) = data.schedules.remove(&old) {
            data.schedules.insert(new, approved);
        }
    })
}
