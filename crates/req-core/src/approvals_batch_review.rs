//! "Review all" of the Approvals inbox: the waiting captures, value panels, hooks or variables of hooks as one list to tick, each with where it
//! goes, what it takes and why it waits. "Confirm selected" says exactly the yes that each row has of its own
//! (`confirm_shown_captures`, `confirm_shown_value_panel`, `approve_shown_hook`), so a row that is no longer what was shown
//! is skipped. A script takes no tick before all of it was on screen.
//! For the UI only: no tool, command line option or file opens, ticks or confirms anything here.

use crate::agent_approval_defaults::{ApprovalPlace, defaults_of};
use crate::hook_editor_state::approvals_of;
use crate::approvals_inbox_captures::{CaptureSource, WaitingCaptures, confirm_shown_captures, is_confirmed, waiting_captures};
use crate::approvals_inbox_records::read_records;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::dashboard_panel_store::collections;
use crate::hook_review::{ShownHook, approve_shown_hook, waiting_hooks};
use crate::hook_write_approvals::{WaitingWrite, confirm_shown_write, waiting_writes};
use crate::item_path::ItemPath;
use crate::request_captures::{Capture, CaptureSource as From};
use crate::response_value_rule::ValueSource;
use crate::secret_mask::SecretSet;
use crate::shown_text::one_line;
use crate::value_panel_approvals::{WaitingValuePanel, confirm_shown_value_panel, panel_reason, waiting_value_panels};
use crate::waiting_reason::{Known, WaitReason};
use crate::workspace_store::Workspace;
use anyhow::Result;

const MAX_LINE_CHARS: usize = 1_000;
const MAX_TARGET_CHARS: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewGroup {
    Captures,
    ValuePanels,
    Hooks,
    HookWrites,
}

#[derive(Clone, Debug, PartialEq)]
enum Waiting {
    Captures(WaitingCaptures),
    ValuePanel(WaitingValuePanel),
    Hook(ShownHook),
    HookWrite(WaitingWrite),
}

/// Texts are masked and one line each, but for the script of a hook, which the user reads as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewRow {
    waiting: Waiting,
    pub reason: WaitReason,
}

fn line(text: &str) -> String {
    one_line(text, MAX_LINE_CHARS)
}

fn capture_text(capture: &Capture) -> String {
    let of = match capture.from {
        From::Body => "body",
        From::Header => "header",
        From::Cookie => "cookie",
        From::Status => "status",
    };
    let regex = if capture.regex.is_empty() { String::new() } else { format!(", part that matches {}", one_line(&capture.regex, MAX_TARGET_CHARS)) };
    let off = if capture.enabled { "" } else { " (switched off)" };
    format!("{} into secret {}{regex}{off}", one_line(format!("{of} {}", capture.path).trim(), MAX_TARGET_CHARS), one_line(&capture.into, MAX_TARGET_CHARS))
}

impl ReviewRow {
    /// "POST shop/login", with the name of the panel in front.
    pub fn title(&self) -> String {
        match &self.waiting {
            Waiting::Captures(waiting) => line(&format!("{} {}", waiting.method, waiting.path)),
            Waiting::ValuePanel(panel) => line(&format!("{} · {} {}", panel.id.name, panel.method, panel.request)),
            Waiting::Hook(hook) => line(&hook.title()),
            Waiting::HookWrite(write) => line(&format!("{} · {}", write.title(), write.place_text())),
        }
    }

    /// The script that has to be read, when the row is about one.
    pub fn hook(&self) -> Option<&ShownHook> {
        if let Waiting::Hook(hook) = &self.waiting { Some(hook) } else { None }
    }

    /// Every address a yes covers, as "https://api.test with dev, prod".
    pub fn addresses(&self) -> Vec<String> {
        let places = match &self.waiting {
            Waiting::Captures(waiting) => &waiting.destinations,
            Waiting::ValuePanel(panel) => &panel.destinations,
            Waiting::Hook(_) | Waiting::HookWrite(_) => return Vec::new(),
        };
        places.iter().map(|text| line(text)).collect()
    }

    /// What is taken out of the answers.
    pub fn takes(&self) -> Vec<String> {
        match &self.waiting {
            Waiting::Captures(waiting) => waiting.captures.iter().map(capture_text).collect(),
            Waiting::ValuePanel(panel) => {
                let from = if panel.source == ValueSource::Header { "header" } else { "body" };
                vec![format!("the number at {from} {} of every response", one_line(&panel.path, MAX_TARGET_CHARS))]
            }
            Waiting::Hook(_) => Vec::new(),
            Waiting::HookWrite(write) => vec![format!("{} secret {}", if write.replaces { "another value in the" } else { "a value in the new" }, one_line(&write.name, MAX_TARGET_CHARS))],
        }
    }

    fn confirm(&self, ws: &Workspace) -> Result<()> {
        match &self.waiting {
            // An equal request above it in the list had the same yes.
            Waiting::Captures(waiting) if is_confirmed(ws, waiting) => Ok(()),
            Waiting::Captures(waiting) => confirm_shown_captures(ws, waiting),
            Waiting::ValuePanel(panel) => confirm_shown_value_panel(ws, panel),
            Waiting::Hook(hook) => approve_shown_hook(ws, hook),
            Waiting::HookWrite(write) => confirm_shown_write(ws, write),
        }
    }

    /// Whether both are about the same request or panel.
    fn same_item(&self, other: &Self) -> bool {
        match (&self.waiting, &other.waiting) {
            (Waiting::Captures(a), Waiting::Captures(b)) => a.path == b.path,
            (Waiting::ValuePanel(a), Waiting::ValuePanel(b)) => a.id == b.id,
            (Waiting::Hook(a), Waiting::Hook(b)) => (&a.item, &a.waiting.place) == (&b.item, &b.waiting.place),
            (Waiting::HookWrite(a), Waiting::HookWrite(b)) => a.id == b.id,
            _ => false,
        }
    }
}

fn rows_of_captures(ws: &Workspace, known: Option<&Known>, mask: &SecretSet) -> Result<Vec<ReviewRow>> {
    let mut rows = Vec::new();
    for collection in collections(ws)? {
        let source = CaptureSource::of(ws, &collection)?;
        for path in ws.request_paths_in(&ItemPath::parse(&collection)?)? {
            // A file that cannot be read is not sent either.
            let Some(waiting) = waiting_captures(ws, &path, &source, mask).ok().flatten().filter(|_| !source.lets_through(&path)) else { continue };
            let reason = source.reason(ws, &path, known, mask).unwrap_or(WaitReason::Unknown);
            rows.push(ReviewRow { waiting: Waiting::Captures(waiting), reason });
        }
    }
    Ok(rows)
}

fn rows_of_hooks(ws: &Workspace) -> Result<Vec<ReviewRow>> {
    let mut rows = Vec::new();
    for collection in collections(ws)? {
        let approvals = approvals_of(ws, &collection)?;
        let waiting = waiting_hooks(ws, &collection)?.into_iter().filter(|hook| approvals.stops(&hook.waiting.place, &hook.waiting.now).is_some());
        rows.extend(waiting.map(|hook| ReviewRow { reason: WaitReason::Hook(hook.waiting.reason), waiting: Waiting::Hook(hook) }));
    }
    Ok(rows)
}

/// What the setting "Agent approvals" lets through takes no tick.
fn waits(ws: &Workspace, collection: &str, place: &ApprovalPlace) -> bool {
    !defaults_of(ws, collection).is_ok_and(|defaults| defaults.let_through(place))
}

fn rows_of(ws: &Workspace, group: ReviewGroup) -> Result<Vec<ReviewRow>> {
    match group {
        ReviewGroup::Hooks => return rows_of_hooks(ws),
        ReviewGroup::HookWrites => return Ok(waiting_writes(ws, &read_records(ws)?).into_iter().filter(|noted| waits(ws, &noted.what.collection, &ApprovalPlace::hook_write(&noted.what.place, &noted.what.environment, &noted.what.name))).map(|noted| ReviewRow { reason: WaitReason::FirstWrite, waiting: Waiting::HookWrite(noted.what) }).collect()),
        ReviewGroup::Captures | ReviewGroup::ValuePanels => {}
    }
    let mask = workspace_secrets(ws).map_err(|error| error.context("the secrets of the workspace could not be read"))?;
    // Without the records no reason is known, so nothing is ticked.
    let known = read_records(ws).ok().map(|records| Known { notes: records.waiting, hosts: records.agent_hosts });
    match group {
        ReviewGroup::Captures => rows_of_captures(ws, known.as_ref(), &mask),
        _ => {
            let row = |panel: WaitingValuePanel| ReviewRow { reason: panel_reason(ws, &panel, known.as_ref(), &mask).unwrap_or(WaitReason::Unknown), waiting: Waiting::ValuePanel(panel) };
            Ok(waiting_value_panels(ws, &mask)?.into_iter().filter(|panel| waits(ws, &panel.id.collection, &ApprovalPlace::panel(&panel.id.name))).map(row).collect())
        }
    }
}

/// The open list: what was read when it opened, and the ticks of the user.
#[derive(Clone, Debug)]
pub struct BatchReview {
    pub group: ReviewGroup,
    rows: Vec<ReviewRow>,
    ticked: Vec<bool>,
    /// Whether all of the row was on screen; only a script is not at once.
    read: Vec<bool>,
}

/// What "Confirm selected" did, by the titles of the rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatchResult {
    pub confirmed: Vec<String>,
    /// Not what was shown any more; nothing was confirmed there.
    pub skipped: Vec<String>,
    /// Could not be stored, and why.
    pub failed: Vec<(String, String)>,
}

impl BatchReview {
    /// Reads many files, so not on the UI thread.
    pub fn open(ws: &Workspace, group: ReviewGroup) -> Result<Self> {
        let rows = rows_of(ws, group)?;
        Ok(Self { group, ticked: rows.iter().map(|row| row.reason.starts_ticked()).collect(), read: rows.iter().map(|row| row.hook().is_none()).collect(), rows })
    }

    /// The script of the row was shown to its end.
    pub fn note_read(&mut self, index: usize) {
        if self.rows.get(index).and_then(ReviewRow::hook).is_some_and(|hook| !hook.is_too_long()) {
            self.read[index] = true;
        }
    }

    pub fn may_tick(&self, index: usize) -> bool {
        self.read.get(index).copied().unwrap_or(false)
    }

    pub fn rows(&self) -> &[ReviewRow] {
        &self.rows
    }

    pub fn is_ticked(&self, index: usize) -> bool {
        self.ticked.get(index).copied().unwrap_or(false)
    }

    /// There is no way to tick more than one row at once, on purpose.
    pub fn toggle(&mut self, index: usize) {
        if let Some(ticked) = self.ticked.get_mut(index).filter(|_| self.read[index]) {
            *ticked = !*ticked;
        }
    }

    pub fn selected(&self) -> usize {
        self.ticked.iter().filter(|ticked| **ticked).count()
    }

    /// The yes to each ticked row, as far as it is still what was shown. Not on the UI thread.
    pub fn confirm_selected(&self, ws: &Workspace) -> BatchResult {
        let mut result = BatchResult::default();
        let ticked: Vec<&ReviewRow> = self.rows.iter().zip(&self.ticked).filter(|(_, ticked)| **ticked).map(|(row, _)| row).collect();
        let now = match rows_of(ws, self.group) {
            Ok(now) => now,
            Err(error) => {
                result.failed = ticked.iter().map(|row| (row.title(), format!("{error:#}"))).collect();
                return result;
            }
        };
        for row in ticked {
            // The reason counts too: an agent may have changed the request and changed it back.
            if !now.contains(row) {
                result.skipped.push(row.title());
                continue;
            }
            match row.confirm(ws) {
                Ok(()) => result.confirmed.push(row.title()),
                // Changed in the moment since `now` was read, or it cannot be stored.
                Err(error) => match rows_of(ws, self.group) {
                    Ok(later) if !later.iter().any(|other| other.same_item(row) && other.waiting == row.waiting) => result.skipped.push(row.title()),
                    _ => result.failed.push((row.title(), format!("{error:#}"))),
                },
            }
        }
        result
    }
}

impl BatchResult {
    /// "3 confirmed · 2 skipped: changed since you opened this"
    pub fn text(&self) -> String {
        let mut parts = vec![format!("{} confirmed", self.confirmed.len())];
        if !self.skipped.is_empty() {
            parts.push(format!("{} skipped: changed since you opened this", self.skipped.len()));
        }
        if !self.failed.is_empty() {
            parts.push(format!("{} not stored because of an error", self.failed.len()));
        }
        parts.join(" · ")
    }
}
