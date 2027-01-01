//! The journal of what chat turns changed: one entry per tool call, each either waiting for review
//! or applied. It drives Apply / Discard per card and for all, and "Undo this turn". Kept in memory
//! for the conversation (and for the changes of MCP agents, one journal for all of them): undo does not survive closing the app (environment snapshots hold secrets
//! and are never written out).

use crate::agent_written_addresses::noting_agent_hosts;
use crate::caller_policy::Caller;
use crate::action_summary::ActionSummary;
use crate::app_paths::now_ms;
use crate::chat_change::{Change, apply_together};
use crate::mcp_client_sessions::short_id;
use crate::workspace_store::Workspace;
use anyhow::{Result, anyhow, ensure};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeState {
    /// Proposed, not on disk.
    Pending,
    Applied,
    Discarded,
    Undone,
}

pub struct JournalEntry {
    pub id: u64,
    pub turn: u64,
    pub call_id: String,
    /// The workspace folder the change belongs to: it is never written into another one.
    pub root: PathBuf,
    pub state: ChangeState,
    pub changes: Vec<Change>,
    /// The changes in words, as the tool card shows them.
    pub summary: ActionSummary,
}

/// Changes of MCP agents that can be taken back; an earlier one is forgotten.
const KEPT_CALLS: usize = 50;

pub struct ChangeJournal {
    /// Tells this journal from every other one, also of an earlier run of the app: the agent activity log names it.
    id: String,
    entries: Vec<JournalEntry>,
    next_id: u64,
}

impl Default for ChangeJournal {
    fn default() -> Self {
        // Without random numbers the time has to do.
        Self { id: short_id().unwrap_or_else(|_| now_ms().to_string()), entries: Vec::new(), next_id: 0 }
    }
}

#[derive(Debug, Default)]
pub struct UndoReport {
    /// Call ids whose applied change was taken back.
    pub undone: Vec<String>,
    /// Call ids whose waiting change was dropped.
    pub discarded: Vec<String>,
    /// Why something was left as it is.
    pub skipped: Vec<String>,
}

/// Whether one of `a` is, is in or holds one of `b`.
pub(crate) fn overlaps(a: &[String], b: &[String]) -> bool {
    let inside = |x: &str, y: &str| x == y || x.strip_prefix(y).is_some_and(|rest| rest.starts_with('/'));
    a.iter().any(|x| b.iter().any(|y| inside(x, y) || inside(y, x)))
}

pub(crate) fn keys_of(changes: &[Change]) -> Vec<String> {
    changes.iter().flat_map(Change::keys).collect()
}

fn keys(entry: &JournalEntry) -> Vec<String> {
    keys_of(&entry.changes)
}

impl ChangeJournal {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// One call of an MCP agent, as a turn of its own. Returns the turn.
    pub fn record_call(&mut self, root: &Path, changes: Vec<Change>, summary: ActionSummary) -> u64 {
        let turn = self.next_id + 1;
        self.record(turn, "", root, ChangeState::Applied, changes, summary);
        self.entries.drain(..self.entries.len().saturating_sub(KEPT_CALLS));
        turn
    }

    pub fn record(&mut self, turn: u64, call_id: &str, root: &Path, state: ChangeState, changes: Vec<Change>, summary: ActionSummary) -> u64 {
        self.next_id += 1;
        self.entries.push(JournalEntry { id: self.next_id, turn, call_id: call_id.to_string(), root: root.to_path_buf(), state, changes, summary });
        self.next_id
    }

    pub fn entry(&self, id: u64) -> Option<&JournalEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn find(&self, turn: u64, call_id: &str) -> Option<&JournalEntry> {
        self.entries.iter().rev().find(|e| e.turn == turn && e.call_id == call_id)
    }

    pub fn pending(&self) -> impl Iterator<Item = &JournalEntry> {
        self.entries.iter().filter(|e| e.state == ChangeState::Pending)
    }

    /// Whether "Undo this turn" has anything left to do.
    pub fn can_undo(&self, turn: u64) -> bool {
        self.entries.iter().any(|e| e.turn == turn && matches!(e.state, ChangeState::Applied | ChangeState::Pending))
    }

    fn index_of_pending(&self, id: u64) -> Result<usize> {
        let at = self.entries.iter().position(|e| e.id == id).ok_or_else(|| anyhow!("this change is no longer known"))?;
        ensure!(self.entries[at].state == ChangeState::Pending, "this change was already decided");
        Ok(at)
    }

    /// Writes a waiting change, after the earlier waiting ones it builds on. Returns the call ids
    /// that are applied now.
    pub fn apply(&mut self, id: u64, ws: &Workspace) -> Result<Vec<String>> {
        let at = self.index_of_pending(id)?;
        ensure!(self.entries[at].root == ws.root(), "this change belongs to another workspace folder");
        let mut needed = vec![at];
        let mut wanted = keys(&self.entries[at]);
        for i in (0..at).rev() {
            let own = keys(&self.entries[i]);
            if self.entries[i].state == ChangeState::Pending && overlaps(&own, &wanted) {
                wanted.extend(own);
                needed.push(i);
            }
        }
        let mut applied = Vec::new();
        for i in needed.into_iter().rev() {
            let entry = &mut self.entries[i];
            // The user says yes to the change; the address in it is the chat's all the same.
            let collections = entry.changes.iter().flat_map(Change::collections).collect();
            let changes = &mut entry.changes;
            noting_agent_hosts(ws, Caller::Chat, None, &collections, || apply_together(changes, ws))?;
            entry.state = ChangeState::Applied;
            applied.push(entry.call_id.clone());
        }
        Ok(applied)
    }

    /// Applies every waiting change in the order they were proposed.
    pub fn apply_all(&mut self, ws: &Workspace) -> (Vec<String>, Vec<String>) {
        let ids: Vec<u64> = self.pending().map(|e| e.id).collect();
        let (mut applied, mut errors) = (Vec::new(), Vec::new());
        for id in ids {
            if self.entry(id).is_some_and(|e| e.state != ChangeState::Pending) {
                continue;
            }
            match self.apply(id, ws) {
                Ok(done) => applied.extend(done),
                Err(error) => errors.push(format!("{error:#}")),
            }
        }
        (applied, errors)
    }

    /// Drops a waiting change and the later waiting ones built on it. Returns their call ids.
    pub fn discard(&mut self, id: u64) -> Result<Vec<String>> {
        let at = self.index_of_pending(id)?;
        let mut taken = keys(&self.entries[at]);
        self.entries[at].state = ChangeState::Discarded;
        let mut dropped = vec![self.entries[at].call_id.clone()];
        for entry in self.entries.iter_mut().skip(at + 1) {
            let own = keys(entry);
            if entry.state == ChangeState::Pending && overlaps(&own, &taken) {
                taken.extend(own);
                entry.state = ChangeState::Discarded;
                dropped.push(entry.call_id.clone());
            }
        }
        Ok(dropped)
    }

    pub fn discard_all(&mut self) -> Vec<String> {
        let waiting = self.entries.iter_mut().filter(|e| e.state == ChangeState::Pending);
        waiting.map(|e| { e.state = ChangeState::Discarded; e.call_id.clone() }).collect()
    }

    /// Takes back everything a turn changed, newest first. A file changed again since (by the user
    /// or a later turn) is left alone and reported.
    pub fn undo_turn(&mut self, turn: u64, ws: &Workspace) -> UndoReport {
        let mut report = UndoReport::default();
        for entry in self.entries.iter_mut().rev().filter(|e| e.turn == turn) {
            match entry.state {
                ChangeState::Pending => {
                    entry.state = ChangeState::Discarded;
                    report.discarded.push(entry.call_id.clone());
                }
                ChangeState::Applied if entry.root != ws.root() => report.skipped.push("a change belongs to another workspace folder".into()),
                ChangeState::Applied => {
                    let done = entry
                        .changes
                        .iter()
                        .try_for_each(|change| change.check_revertible(ws))
                        .and_then(|()| entry.changes.iter().rev().try_for_each(|change| change.revert(ws)));
                    match done {
                        Ok(()) => {
                            entry.state = ChangeState::Undone;
                            report.undone.push(entry.call_id.clone());
                        }
                        Err(error) => report.skipped.push(format!("{error:#}")),
                    }
                }
                ChangeState::Discarded | ChangeState::Undone => {}
            }
        }
        report
    }
}
