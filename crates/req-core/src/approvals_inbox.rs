//! The Approvals inbox: everything in the open workspace that waits for a yes of the user, or was refused
//! while nobody looked, as one plain list. It decides nothing by itself. Each entry leads to the approval that
//! exists for it (`capture_approvals`, `schedule_approvals`, the allowed hosts, `git_repository_trust`),
//! and what can be done here goes through the same functions. Texts hold names, never values, and are
//! masked like the results of tools. For the UI only: no tool, command line option or file reads or
//! changes it. What takes effect without a yes, by the setting "Agent approvals", is listed too (`approvals_let_through`).

use crate::shown_text::one_line;
use crate::agent_approval_defaults::ApprovalPlace;
use crate::app_paths::now_ms;
use crate::approvals_let_through::{LetThrough, allowed_actions, only_recent};
use crate::approvals_inbox_captures::{CaptureSource, waiting_captures};
use crate::approvals_inbox_hosts::{blocked_hosts, who};
use crate::approvals_inbox_records::{Noted, Records, edit_records, read_records};
use crate::approvals_inbox_runs::{pending_runs, pending_schedules};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::dashboard_panel_store::collections;
use crate::git_repository_trust::{RepositoryAccess, repository_access};
use crate::agent_approval_defaults::defaults_of;
use crate::hook_editor_state::approvals_of;
use crate::hook_review::{ShownHook, waiting_hooks};
use crate::hook_write_approvals::{WaitingWrite, waiting_writes};
use crate::item_path::ItemPath;
use crate::schedule_approvals::forget_outdated_approval;
use crate::schedule_job::JobId;
use crate::secret_mask::SecretSet;
use crate::response_value_rule::ValueSource;
use crate::value_panel_approvals::{WaitingValuePanel, waiting_value_panels};
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, bail, ensure};
use std::path::PathBuf;

pub use crate::approvals_inbox_captures::{WaitingCaptures, confirm_shown_captures};
pub use crate::approvals_inbox_hosts::{HostToAllow, allow_shown_host, host_to_allow};
pub use crate::value_panel_approvals::confirm_shown_value_panel;
pub use crate::approvals_inbox_records::records_changed_at;
pub use crate::approvals_let_through::{read_inbox, revoke_let_through};
pub use crate::one_time_pass::{ShownRow, allow_next_time, note_unanswered_question};

/// What an agent asked, as the prompt said it.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownQuestion {
    pub rows: Vec<ShownRow>,
    /// The user has allowed the same call; it has not come yet.
    pub allowed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PendingKind {
    /// `confirm_shown_captures` says yes.
    Captures(WaitingCaptures),
    /// `hook_review::approve_shown_hook` says yes.
    Hook(ShownHook),
    /// `hook_write_approvals::confirm_shown_write` says yes.
    HookWrite(WaitingWrite),
    /// Approved in the Run tab (`schedule_approvals`). `refused`: the record of a run that was refused;
    /// `outdated`: the folder itself has an approval, which no longer counts.
    CommandLineRun { folder: ItemPath, environment: Option<String>, refused: Option<u64>, outdated: bool },
    /// A panel or check that is paused.
    Schedule(JobId),
    /// `confirm_shown_value_panel` says yes.
    ValuePanel(WaitingValuePanel),
    /// `allow_shown_host` takes `allow`; `None` when that alone would not help or the host is a secret.
    BlockedHost { id: u64, collection: Option<String>, request: Option<ItemPath>, allow: Option<HostToAllow> },
    /// An agent asked and the prompt closed itself. `allow_next_time` says yes to the same call; `question` is `None`
    /// when that is not possible.
    UnansweredQuestion { id: u64, item: Option<ItemPath>, folder: bool, question: Option<ShownQuestion> },
    /// Done without a question, by the setting. `revoke_let_through` makes the app ask the next time.
    AllowedAction { id: u64 },
    /// Git marks are off until the user trusts it. Every collection has the switch; `collection` is one.
    Repository { path: PathBuf, collection: Option<String> },
}

impl PendingKind {
    /// Whether something stands still until the user decides. The rest is there to be known.
    pub fn needs_decision(&self) -> bool {
        match self {
            Self::Captures(_) | Self::Hook(_) | Self::HookWrite(_) | Self::CommandLineRun { .. } | Self::Schedule(_) | Self::ValuePanel(_) => true,
            Self::BlockedHost { .. } | Self::UnansweredQuestion { .. } | Self::AllowedAction { .. } | Self::Repository { .. } => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PendingItem {
    pub kind: PendingKind,
    pub what: String,
    /// Collection, folder or request, and environment.
    pub place: String,
    pub why: String,
    /// Since when, or the last time; `None` = nobody noted it.
    pub at_ms: Option<u64>,
    pub times: u32,
    /// It is in effect all the same: the setting "Agent approvals" let it through. For the user to know, and to revoke.
    pub allowed: Option<LetThrough>,
}

/// Long enough for every address; only text of an agent gets there.
pub(crate) const MAX_ROW_CHARS: usize = 1_500;

impl PendingItem {
    pub(crate) fn new(kind: PendingKind, what: String, place: String, why: String) -> Self {
        let line = |text: &str| one_line(text, MAX_ROW_CHARS);
        Self { kind, what: line(&what), place: line(&place), why: line(&why), at_ms: None, times: 1, allowed: None }
    }

    /// Whether something stands still until the user decides.
    pub fn needs_decision(&self) -> bool {
        self.allowed.is_none() && self.kind.needs_decision()
    }

    pub(crate) fn noted<T>(self, noted: &Noted<T>) -> Self {
        Self { at_ms: Some(noted.at_ms), times: noted.times, ..self }
    }

    /// Whether `dismiss` has something to forget: what happened once or no longer counts, not what still waits.
    pub fn can_be_dismissed(&self) -> bool {
        match &self.kind {
            _ if self.allowed.is_some() => false,
            PendingKind::Captures(_) | PendingKind::Hook(_) | PendingKind::Schedule(_) | PendingKind::ValuePanel(_) | PendingKind::AllowedAction { .. } => false,
            PendingKind::CommandLineRun { refused, outdated, .. } => refused.is_some() || *outdated,
            PendingKind::HookWrite(_) | PendingKind::BlockedHost { .. } | PendingKind::UnansweredQuestion { .. } | PendingKind::Repository { .. } => true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inbox {
    /// Grouped by kind.
    pub items: Vec<PendingItem>,
    /// What could not be looked at, and why.
    pub problems: Vec<String>,
}

impl Inbox {
    /// For the badge. An agent can write entries of the other kinds as often as it likes.
    pub fn decisions(&self) -> usize {
        self.items.iter().filter(|item| item.needs_decision()).count()
    }
}

pub(crate) fn place_of(item: &str, environment: Option<&str>) -> String {
    environment.map_or_else(|| item.to_string(), |name| format!("{item} · environment {name}"))
}

fn item_path(path: &Option<String>) -> Option<ItemPath> {
    path.as_deref().and_then(|path| ItemPath::parse(path).ok())
}

fn pending_captures(ws: &Workspace, collection: &str, mask: &SecretSet) -> Result<Vec<PendingItem>> {
    let source = CaptureSource::of(ws, collection)?;
    let mut found = Vec::new();
    for path in ws.request_paths_in(&ItemPath::parse(collection)?)? {
        // A file that cannot be read is not sent either.
        let Ok(Some(waiting)) = waiting_captures(ws, &path, &source, mask) else { continue };
        let names: Vec<&str> = waiting.captures.iter().map(|capture| capture.into.as_str()).collect();
        let what = format!("Captures into {}", names.join(", "));
        let why = format!("Goes to {}. Not written by you, or the request or where it goes changed since you confirmed. Until then the value is not stored.", waiting.destinations.join(" · "));
        let (keys, names, goes) = (waiting.content(), names.join(", "), waiting.destinations.join(" · "));
        let item = PendingItem::new(PendingKind::Captures(waiting), what, path.as_str().to_string(), why);
        found.push(if source.lets_through(&path) { item.let_through(collection, ApprovalPlace::captures(Some(&path)), &keys, format!("Goes to {goes}. Every send stores what the server answers in {names}. Not confirmed by you.")) } else { item });
    }
    Ok(found)
}

fn pending_hooks(ws: &Workspace, collection: &str) -> Result<Vec<PendingItem>> {
    let approvals = approvals_of(ws, collection)?;
    let item = |hook: ShownHook| {
        let title = crate::hook_review::slot_title(hook.waiting.place.slot());
        let why = format!("{} Until you approve it, nothing is sent that would run it.", hook.waiting.reason.text());
        let item = PendingItem::new(PendingKind::Hook(hook.clone()), title.to_string(), hook.place(), why);
        if approvals.stops(&hook.waiting.place, &hook.waiting.now).is_some() {
            return item;
        }
        let item = PendingItem { what: format!("Hook: {title}"), ..item };
        item.let_through(collection, ApprovalPlace::hook(&hook.waiting.place), &hook.waiting.now, format!("{} It is used without your review.", hook.waiting.reason.text()))
    };
    Ok(waiting_hooks(ws, collection)?.into_iter().map(item).collect())
}

fn pending_writes(ws: &Workspace, records: &Records) -> Vec<PendingItem> {
    let item = |noted: Noted<WaitingWrite>| {
        let write = &noted.what;
        let item = PendingItem::new(PendingKind::HookWrite(write.clone()), write.title(), write.place_text(), write.what_happens()).noted(&noted);
        let place = ApprovalPlace::hook_write(&write.place, &write.environment, &write.name);
        if !approvals_of(ws, &write.collection).is_ok_and(|approvals| approvals.defaults.let_through(&place)) {
            return item;
        }
        item.let_through(&write.collection, place, write.script(), format!("The hook keeps values in the secret variable {}. Not confirmed by you.", write.name))
    };
    waiting_writes(ws, records).into_iter().map(item).collect()
}

fn value_panels(ws: &Workspace, mask: &SecretSet) -> Result<Vec<PendingItem>> {
    let item = |panel: WaitingValuePanel| {
        let allowed = defaults_of(ws, &panel.id.collection).is_ok_and(|defaults| defaults.let_through(&ApprovalPlace::panel(&panel.id.name)));
        let what = format!("Value panel {}", panel.id.name);
        let place = format!("{} · {}", panel.request, panel.environment.as_ref().map_or_else(|| "any environment".to_string(), |name| format!("environment {name}")));
        let from = if panel.source == ValueSource::Header { "header" } else { "body value" };
        let why = format!("Goes to {}. Would keep one number of every response to this request, logged ones and your own included: {from} {}. It sends {}. Not made by you, or the panel, its request or where that goes changed since you confirmed. Until then nothing is shown.", panel.destinations.join(" · "), one_line(&panel.path, 200), one_line(&panel.sends(), 300));
        let (id, content, goes) = (panel.id.clone(), panel.content(), format!("Keeps one number of every response to this request, your own included: {from} {}. The request goes to {}. Not confirmed by you.", one_line(&panel.path, 200), panel.destinations.join(" · ")));
        let item = PendingItem::new(PendingKind::ValuePanel(panel), what, place, why);
        if allowed { item.let_through(&id.collection, ApprovalPlace::panel(&id.name), &content, goes) } else { item }
    };
    Ok(waiting_value_panels(ws, mask)?.into_iter().map(item).collect())
}

fn unanswered_questions(records: &Records, mask: &SecretSet) -> Vec<PendingItem> {
    let now = now_ms();
    let item = |noted: &Noted<_>| {
        let asked: &crate::approvals_inbox_records::UnansweredQuestion = &noted.what;
        let allowed = asked.allowed_until(now).is_some();
        // Masked again: a secret may have come since.
        let rows = || asked.shown.iter().map(|row| ShownRow { text: mask.mask(&row.text), ..row.clone() }).collect();
        let question = asked.key.as_ref().map(|_| ShownQuestion { rows: rows(), allowed });
        let kind = PendingKind::UnansweredQuestion { id: noted.id, item: item_path(&asked.item_path), folder: asked.folder, question };
        let place = place_of(asked.item_path.as_deref().or(asked.collection.as_deref()).unwrap_or(if asked.key.is_some() && asked.destination.is_empty() { "in this project" } else { "outside a collection" }), asked.environment.as_deref());
        let to = if asked.destination.is_empty() { String::new() } else { format!(" It would have gone to {}.", asked.destination) };
        let so = if allowed { " You have allowed it: exactly the same call passes once, within a day of your yes." } else { "" };
        PendingItem::new(kind, asked.what.clone(), place, format!("{} asked and nobody answered in time, so it was denied.{to}{so}", who(asked.caller, asked.client.as_deref()))).noted(noted)
    };
    records.unanswered.iter().rev().map(item).collect()
}

fn repository(ws: &Workspace, records: &Records, collection: Option<&String>) -> Option<PendingItem> {
    let RepositoryAccess::Untrusted { repository } = repository_access(ws) else { return None };
    if records.quiet_repository.as_deref() == repository.to_str() {
        return None;
    }
    let why = "This workspace belongs to a repository outside its folder. Git marks stay off until you trust it.".to_string();
    let shown = repository.display().to_string();
    Some(PendingItem::new(PendingKind::Repository { path: repository, collection: collection.cloned() }, "Git repository".to_string(), shown, why))
}

/// Reads many files, so not on the UI thread. One part that cannot be read does not hide the others.
pub fn pending_approvals(ws: &Workspace) -> Inbox {
    let mut inbox = Inbox::default();
    // Without the secrets nothing can be masked.
    let (mask, collections) = match (workspace_secrets(ws), collections(ws)) {
        (Ok(mask), Ok(collections)) => (mask, collections),
        (Err(error), _) | (_, Err(error)) => {
            inbox.problems.push(format!("The secrets of the workspace could not be read, so nothing is listed: {}", error.root_cause()));
            return inbox;
        }
    };
    let (records, problem) = read_records(ws).map_or_else(|error| (Records::default(), Some(error)), |records| (records, None));
    inbox.problems.extend(problem.map(|error| format!("{error:#}")));
    let mut add = |found: Result<Vec<PendingItem>>, what: &str| match found {
        Ok(found) => inbox.items.extend(found),
        Err(error) => inbox.problems.push(format!("{what}: {error:#}")),
    };
    for collection in &collections {
        add(pending_captures(ws, collection, &mask), collection);
    }
    for collection in &collections {
        add(pending_hooks(ws, collection), collection);
    }
    add(Ok(pending_writes(ws, &records)), "Variables of hooks");
    for collection in &collections {
        add(pending_runs(ws, collection, &records.runs), collection);
    }
    add(pending_schedules(ws), "Schedules");
    add(value_panels(ws, &mask), "Value panels");
    add(blocked_hosts(ws, &records, &mask), "Blocked hosts");
    add(Ok(unanswered_questions(&records, &mask)), "Questions of agents");
    add(Ok(repository(ws, &records, collections.first()).into_iter().collect()), "Repository");
    add(Ok(allowed_actions(&records)), "What the setting allowed");
    // Last, whatever they are about: nothing of them waits.
    let (allowed, waiting): (Vec<_>, Vec<_>) = only_recent(std::mem::take(&mut inbox.items), &records).into_iter().partition(|item| item.allowed.is_some());
    inbox.items = [waiting, allowed].concat();
    for item in &mut inbox.items {
        [&mut item.what, &mut item.place, &mut item.why].into_iter().for_each(|text| *text = mask.mask(text));
    }
    inbox.problems.iter_mut().for_each(|text| *text = mask.mask(text));
    inbox
}

/// Forgets what happened; allows nothing. What happened again after the row was shown stays.
pub fn dismiss(ws: &Workspace, item: &PendingItem) -> Result<()> {
    fn forget<T>(list: &mut Vec<Noted<T>>, id: u64, seen: Option<u64>) {
        list.retain(|noted| noted.id != id || seen.is_none_or(|seen| noted.at_ms > seen));
    }
    let seen = item.at_ms;
    ensure!(item.allowed.is_none(), "this is in effect; revoke it to make it wait");
    match &item.kind {
        PendingKind::CommandLineRun { folder, environment, refused, outdated } if refused.is_some() || *outdated => {
            if *outdated {
                forget_outdated_approval(ws, &JobId::CommandLine { path: folder.as_str().to_string(), environment: environment.clone() })?;
            }
            refused.map_or(Ok(()), |id| edit_records(ws, |records| forget(&mut records.runs, id, seen)))
        }
        // The next send asks again.
        PendingKind::HookWrite(write) => edit_records(ws, |records| forget(&mut records.hook_writes, write.id, seen)),
        PendingKind::BlockedHost { id, .. } => edit_records(ws, |records| forget(&mut records.blocked, *id, seen)),
        PendingKind::UnansweredQuestion { id, .. } => edit_records(ws, |records| forget(&mut records.unanswered, *id, seen)),
        PendingKind::Repository { path, .. } => {
            let path = path.to_str().context("the path of the repository is not valid text")?.to_string();
            edit_records(ws, |records| records.quiet_repository = Some(path))
        }
        PendingKind::Captures(_) | PendingKind::Hook(_) | PendingKind::Schedule(_) | PendingKind::ValuePanel(_) | PendingKind::CommandLineRun { .. } | PendingKind::AllowedAction { .. } => bail!("this entry waits for a decision and cannot be dismissed"),
    }
}
