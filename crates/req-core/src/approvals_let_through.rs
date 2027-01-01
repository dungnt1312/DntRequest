//! What took effect without the user's yes, by the setting "Agent approvals": the rows "Allowed by setting" of the
//! Approvals inbox, for a day each, the lines about them in the agent activity log, and "Revoke". For the UI only, but for
//! the notes, which the code writes that let something through.

use crate::agent_activity_log::ActivityRow;
use crate::agent_approval_defaults::{ApprovalPlace, revoke_place};
use crate::agent_approval_settings::ApprovalKind;
use crate::app_paths::now_ms;
use crate::approvals_inbox::{Inbox, PendingItem, PendingKind, pending_approvals};
use crate::approvals_inbox_hosts::who;
use crate::approvals_inbox_records::{Noted, Records, edit_records};
use crate::caller_policy::Caller;
use crate::action_summary::name_list;
use crate::project_ref::ProjectKey;
use crate::question_fingerprint::fingerprint;
use crate::request_log_store::RequestLog;
use crate::workspace_store::Workspace;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SHOWN_MS: u64 = 24 * 60 * 60 * 1000;
/// Things ever listed. The oldest go, and are listed once more should they still be there.
const MAX_SEEN: usize = 10_000;
/// `ActivityRow::caller` and `ActivityRow::asked` of what the setting decided.
pub const BY_SETTING: &str = "by_setting";

/// Marks a row of the inbox as in effect.
#[derive(Clone, Debug, PartialEq)]
pub struct LetThrough {
    collection: String,
    place: ApprovalPlace,
    /// Hash of what it is; another content at the place is listed anew. `None` = it happened once and has its own record.
    seen_as: Option<String>,
}

/// Something that is over once it happened, or that stands in no file. Texts are masked and hold no value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AllowedAction {
    pub collection: String,
    pub place: ApprovalPlace,
    pub what: String,
    pub shown_place: String,
    pub why: String,
    pub caller: Caller,
    pub client: Option<String>,
    /// The activity log says it in the row of the call.
    pub in_call: bool,
}

/// Best effort: what is noted has been allowed already.
pub(crate) fn note_allowed_action(ws: &Workspace, action: AllowedAction) {
    if let Err(error) = edit_records(ws, |records| records.note_allowed(action)) {
        crate::error_log::note_error("could not note what was allowed by the setting", error.as_ref());
    }
}

impl PendingItem {
    /// It would wait, but the setting lets it through. `content`: what it is, for telling it from another one at the place.
    pub(crate) fn let_through(self, collection: &str, place: ApprovalPlace, content: &str, why: String) -> Self {
        let seen_as = fingerprint(&[format!("{collection}{place:?}").as_bytes(), content.as_bytes()]);
        Self { why: crate::shown_text::one_line(&why, crate::approvals_inbox::MAX_ROW_CHARS), at_ms: None, times: 1, allowed: Some(LetThrough { collection: collection.to_string(), place, seen_as: Some(seen_as) }), ..self }
    }
}

pub(crate) fn allowed_actions(records: &Records) -> Vec<PendingItem> {
    let item = |noted: &Noted<AllowedAction>| {
        let action = &noted.what;
        let why = format!("{} did this. {}", who(action.caller, action.client.as_deref()), action.why);
        let item = PendingItem::new(PendingKind::AllowedAction { id: noted.id }, action.what.clone(), action.shown_place.clone(), why).noted(noted);
        PendingItem { allowed: Some(LetThrough { collection: action.collection.clone(), place: action.place.clone(), seen_as: None }), ..item }
    };
    records.allowed.iter().rev().map(item).collect()
}

/// Gives each row that is in effect the time it was first seen, and leaves out those of more than a day ago.
pub(crate) fn only_recent(items: Vec<PendingItem>, records: &Records) -> Vec<PendingItem> {
    let now = now_ms();
    let recent = |mut item: PendingItem| {
        let Some(allowed) = &item.allowed else { return Some(item) };
        if let Some(seen_as) = &allowed.seen_as {
            item.at_ms = records.let_through_since.get(seen_as).copied();
        }
        item.at_ms.is_none_or(|at| now.saturating_sub(at) < SHOWN_MS).then_some(item)
    };
    items.into_iter().filter_map(recent).collect()
}

fn forget_oldest(seen: &mut BTreeMap<String, u64>) {
    if seen.len() > MAX_SEEN {
        let mut times: Vec<u64> = seen.values().copied().collect();
        times.sort_unstable();
        let oldest = times[seen.len() - MAX_SEEN];
        seen.retain(|_, at| *at >= oldest);
    }
}

/// One line per kind: at the first start there may be many at once.
fn activity_of(ws: &Workspace, kind: ApprovalKind, items: &[&PendingItem]) -> ActivityRow {
    let names = |text: fn(&PendingItem) -> &str| name_list(items.iter().map(|item| text(item)));
    ActivityRow {
        project: Some(ProjectKey::of(ws)),
        at_ms: now_ms(),
        caller: BY_SETTING.to_string(),
        tool: "agent_approvals".to_string(),
        group: "Write".to_string(),
        target: Some(names(|item| &item.place)),
        outcome: "done".to_string(),
        asked: Some(BY_SETTING.to_string()),
        summary: Some(format!("{}: allowed by default setting: {}", kind.label(), names(|item| &item.what))),
        ..Default::default()
    }
}

/// `pending_approvals` for the app: what the setting let through and nobody has noted yet gets its time and its line in the
/// activity log. Not on the UI thread.
pub fn read_inbox(ws: &Workspace, log: Option<&RequestLog>) -> Inbox {
    let mut inbox = pending_approvals(ws);
    let new: Vec<(String, usize)> = inbox.items.iter().enumerate().filter(|(_, item)| item.at_ms.is_none()).filter_map(|(at, item)| Some((item.allowed.as_ref()?.seen_as.clone()?, at))).collect();
    let unlogged: Vec<(usize, u64)> = inbox.items.iter().enumerate().filter_map(|(at, item)| if let PendingKind::AllowedAction { id } = item.kind { Some((at, id)) } else { None }).collect();
    let (now, mut to_log) = (now_ms(), Vec::new());
    if new.is_empty() && unlogged.is_empty() {
        return inbox;
    }
    let records = crate::approvals_inbox_records::read_records(ws).unwrap_or_default();
    let unlogged: Vec<(usize, u64)> = unlogged.into_iter().filter(|(_, id)| records.allowed.iter().any(|noted| noted.id == *id && !noted.what.in_call)).collect();
    if new.is_empty() && unlogged.is_empty() {
        return inbox;
    }
    let written = edit_records(ws, |records| {
        for (seen_as, at) in &new {
            // Another process, or another panel on the project, may have been faster.
            records.let_through_since.entry(seen_as.clone()).or_insert_with(|| {
                to_log.push(*at);
                now
            });
        }
        for (at, id) in &unlogged {
            if let Some(noted) = records.allowed.iter_mut().find(|noted| noted.id == *id && !noted.what.in_call) {
                noted.what.in_call = true;
                to_log.push(*at);
            }
        }
        forget_oldest(&mut records.let_through_since);
    });
    if let Err(error) = written {
        inbox.problems.push(format!("What was allowed by the setting could not be noted: {error:#}"));
        return inbox;
    }
    for (_, at) in &new {
        inbox.items[*at].at_ms = Some(now);
    }
    if let Some(log) = log {
        for kind in ApprovalKind::ALL {
            let of_kind: Vec<&PendingItem> = to_log.iter().map(|at| &inbox.items[*at]).filter(|item| item.allowed.as_ref().is_some_and(|allowed| allowed.place.kind() == kind)).collect();
            if !of_kind.is_empty() {
                log.append_activity(activity_of(ws, kind, &of_kind), Default::default());
            }
        }
    }
    inbox
}

/// "Revoke" of a row "Allowed by setting": it waits from now on, or agents are asked about it. What was done stays done.
/// Returns what to tell the user.
pub fn revoke_let_through(ws: &Workspace, item: &PendingItem) -> Result<String> {
    let allowed = item.allowed.as_ref().context("this entry was not allowed by the setting")?;
    revoke_place(ws, &allowed.collection, &allowed.place)?;
    let PendingKind::AllowedAction { id } = item.kind else { return Ok(format!("{} waits for you now.", item.what)) };
    edit_records(ws, |records| records.allowed.retain(|noted| noted.id != id))?;
    Ok(match allowed.place.kind() {
        ApprovalKind::SecretValues => "You are asked before an agent changes this variable again. What was stored stays.".to_string(),
        ApprovalKind::MovedRequests => format!("You are asked before an agent changes where requests of {} go. This change stays; \"Undo\" is in Agent activity.", allowed.collection),
        ApprovalKind::Captures => format!("Captures of requests that are not saved in {} are not stored any more.", allowed.collection),
        _ => bail!("this entry cannot be revoked"),
    })
}