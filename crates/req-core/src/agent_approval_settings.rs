//! "Agent approvals": what happens by default where the user could be asked first. One switch per kind, for the whole
//! profile: `Allow` = it takes effect at once and is listed in Approvals for a day, `Ask` = it waits for the user's yes.
//! Kept in `<data dir>/vault/agent-approvals.dat` (DPAPI), never in a workspace file. For Settings only: no tool, import,
//! hook, command line option or MCP call reads or changes it. It never decides where a secret may go.

use crate::app_paths::{now_ms, write_file_atomic};
use crate::windows_dpapi_secret::{protect, unprotect};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    /// `capture_approvals`
    Captures,
    /// `hook_write_approvals`
    HookWrites,
    /// Panels and checks: `schedule_approvals`, `value_panel_approvals`
    Schedules,
    /// `schedule_approvals::command_line_plan`
    CommandLine,
    /// An agent gives a secret another value or removes it, or changes what the user had switched off.
    SecretValues,
    /// An agent's change makes an existing request go to another server, renames an environment or makes it the default.
    MovedRequests,
    /// `hook_approvals`
    Hooks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultAnswer {
    Allow,
    Ask,
}

impl ApprovalKind {
    pub const ALL: [Self; 7] = [Self::Captures, Self::HookWrites, Self::Schedules, Self::CommandLine, Self::SecretValues, Self::MovedRequests, Self::Hooks];

    pub fn label(self) -> &'static str {
        match self {
            Self::Captures => "Capture into a secret",
            Self::HookWrites => "Variables written by hooks",
            Self::Schedules => "Panels and scheduled checks",
            Self::CommandLine => "Command line runs",
            Self::SecretValues => "Replace a secret",
            Self::MovedRequests => "Send to another server",
            Self::Hooks => "Hook scripts",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Captures => "Store part of an answer in a secret variable",
            Self::HookWrites => "The first time a hook writes one",
            Self::Schedules => "They start by themselves",
            Self::CommandLine => "Folders you have not approved",
            Self::SecretValues => "Or remove one, or switch on what you switched off",
            Self::MovedRequests => "Secrets still go to allowed hosts only",
            Self::Hooks => "Run what an agent wrote around your requests",
        }
    }

    pub fn warning(self) -> Option<&'static str> {
        (self == Self::Hooks).then_some("A script can transform a secret so that masking no longer recognises it in an answer; choose Ask if agents you do not fully trust write hooks.")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentApprovals {
    pub captures: DefaultAnswer,
    pub hook_writes: DefaultAnswer,
    pub schedules: DefaultAnswer,
    pub command_line: DefaultAnswer,
    pub secret_values: DefaultAnswer,
    pub moved_requests: DefaultAnswer,
    pub hooks: DefaultAnswer,
}

impl AgentApprovals {
    /// What a profile starts with. The default of one kind is its line here.
    pub const RELAXED: Self = Self {
        captures: DefaultAnswer::Allow,
        hook_writes: DefaultAnswer::Allow,
        schedules: DefaultAnswer::Allow,
        command_line: DefaultAnswer::Allow,
        secret_values: DefaultAnswer::Allow,
        moved_requests: DefaultAnswer::Allow,
        hooks: DefaultAnswer::Allow,
    };

    /// As in version 0.4.0.
    pub const STRICT: Self = Self {
        captures: DefaultAnswer::Ask,
        hook_writes: DefaultAnswer::Ask,
        schedules: DefaultAnswer::Ask,
        command_line: DefaultAnswer::Ask,
        secret_values: DefaultAnswer::Ask,
        moved_requests: DefaultAnswer::Ask,
        hooks: DefaultAnswer::Ask,
    };

    pub fn answer(&self, kind: ApprovalKind) -> DefaultAnswer {
        match kind {
            ApprovalKind::Captures => self.captures,
            ApprovalKind::HookWrites => self.hook_writes,
            ApprovalKind::Schedules => self.schedules,
            ApprovalKind::CommandLine => self.command_line,
            ApprovalKind::SecretValues => self.secret_values,
            ApprovalKind::MovedRequests => self.moved_requests,
            ApprovalKind::Hooks => self.hooks,
        }
    }

    pub fn with(mut self, kind: ApprovalKind, answer: DefaultAnswer) -> Self {
        let field = match kind {
            ApprovalKind::Captures => &mut self.captures,
            ApprovalKind::HookWrites => &mut self.hook_writes,
            ApprovalKind::Schedules => &mut self.schedules,
            ApprovalKind::CommandLine => &mut self.command_line,
            ApprovalKind::SecretValues => &mut self.secret_values,
            ApprovalKind::MovedRequests => &mut self.moved_requests,
            ApprovalKind::Hooks => &mut self.hooks,
        };
        *field = answer;
        self
    }
}

impl Default for AgentApprovals {
    fn default() -> Self {
        Self::RELAXED
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StoredApprovals {
    pub approvals: AgentApprovals,
    /// When the user last chose Allow, per kind: what they revoked before that counts no more.
    pub allowed_since_ms: BTreeMap<ApprovalKind, u64>,
}

fn file_of(data_dir: &Path) -> PathBuf {
    data_dir.join("vault").join("agent-approvals.dat")
}

fn read(data_dir: &Path) -> Result<StoredApprovals> {
    let blob = match std::fs::read(file_of(data_dir)) {
        Ok(blob) => blob,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(StoredApprovals::default()),
        Err(error) => return Err(error).context("cannot read the agent approvals"),
    };
    serde_json::from_slice(&unprotect(&blob).context("cannot decrypt the agent approvals")?).context("the agent approvals are damaged")
}

/// One that cannot be read asks: the user may have chosen that.
pub(crate) fn stored(data_dir: &Path) -> StoredApprovals {
    read(data_dir).unwrap_or_else(|_| StoredApprovals { approvals: AgentApprovals::STRICT, ..Default::default() })
}

pub fn load_agent_approvals(data_dir: &Path) -> AgentApprovals {
    stored(data_dir).approvals
}

/// `chosen`: the switches the user pressed. "Allow" also ends what was revoked of that kind.
pub fn save_agent_approvals(data_dir: &Path, approvals: AgentApprovals, chosen: &[ApprovalKind]) -> Result<()> {
    let mut stored = stored(data_dir);
    stored.approvals = approvals;
    let now = now_ms();
    stored.allowed_since_ms.extend(chosen.iter().filter(|kind| approvals.answer(**kind) == DefaultAnswer::Allow).map(|kind| (*kind, now)));
    let file = file_of(data_dir);
    std::fs::create_dir_all(data_dir.join("vault")).context("cannot make the folder of the agent approvals")?;
    let blob = protect(&serde_json::to_vec(&stored)?).context("cannot encrypt the agent approvals")?;
    write_file_atomic(&file, &blob).context("cannot write the agent approvals")?;
    crate::workspace_store::bump_change_counter();
    Ok(())
}

/// For a review copy, which has a data folder of its own: it answers as the real one does.
pub(crate) fn copy_agent_approvals(from: &Path, to: &Path) -> Result<()> {
    if !file_of(from).exists() {
        return Ok(());
    }
    std::fs::create_dir_all(to.join("vault"))?;
    std::fs::copy(file_of(from), file_of(to)).map(drop).context("cannot copy the agent approvals")
}