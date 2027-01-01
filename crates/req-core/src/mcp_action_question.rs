//! "May this agent do that?": the question behind a permission set to Ask, both for the app's own
//! MCP server and for external tools flagged "Ask before calling", and the chat's question about deleting.
//! A yes counts for what was shown: when that has changed by the time of the yes, nothing is done.

use crate::action_summary::{TLS, one_line};
use crate::agent_approval_defaults::{ApprovalPlace, defaults_of};
use crate::agent_written_addresses::collections_in;
use crate::approvals_let_through::{AllowedAction, note_allowed_action};
use crate::action_summary_variables::SECRET_REPLACED;
use crate::api_tool_environments::{ReplacedSecrets, edits_let_through, replaced_secrets};
use crate::mcp_session_allow::SessionAllows;
use crate::mcp_tool_permissions::ToolGroup;
use crate::action_plan::summary_of_call;
use crate::api_tool_delete_entry::DELETE_ENTRY;
use crate::action_summary::ActionSummary;
use crate::api_tool_registry::{ToolContext, default_registry};
use crate::caller_policy::Caller;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::project_ref::ProjectRef;
use crate::secret_mask::SecretSet;
use crate::variable_edit::{SET_VARIABLE, SET_VARIABLES, SetCall};
use anyhow::{Result, anyhow};
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};

/// Part of the answer to an agent whose approved change is no longer the one the user saw.
pub(crate) const CHANGED_SINCE: &str = "changed since you were asked";

/// Every text is masked.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionQuestion {
    pub caller: Caller,
    /// What an MCP agent calls itself (`caller_policy::mcp_agent_text`).
    pub client: Option<String>,
    /// `None` = the tool of an external server, which is about no project.
    pub project: Option<ProjectRef>,
    /// What would happen, for example "Delete shop/login".
    pub action: String,
    /// It is about deleting, which the chat asks in its own panel.
    pub deletes: bool,
    /// The group "Allow for this session" would let through. `None` = the question has no such button, since it would
    /// be asked again all the same.
    pub session_group: Option<ToolGroup>,
    pub summary: ActionSummary,
}

/// Blocks until the owner answers; `false` means "do not run it".
pub type ConfirmAction = Arc<dyn Fn(&ActionQuestion) -> bool + Send + Sync>;

/// For places without anyone to ask.
pub fn refuse_all() -> ConfirmAction {
    Arc::new(|_| false)
}

/// Approved actions that were not done, for a note on the screen: the user pressed "Allow" and would think
/// it happened.
static NOT_DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Actions not shown yet; the UI polls this.
pub fn take_not_done() -> Vec<String> {
    std::mem::take(&mut NOT_DONE.lock().unwrap_or_else(PoisonError::into_inner))
}

impl ActionQuestion {
    /// The question about a call of one of the app's own tools.
    pub(crate) fn of_call(ctx: &ToolContext, name: &str, args: &Value) -> Result<Self> {
        let summary = summary_of_call(ctx, name, args)?;
        let mask = workspace_secrets(&ctx.workspace)?;
        let action = mask.mask(&default_registry().label(name, args));
        let project = Some(ProjectRef::of(&ctx.workspace).masked(&mask));
        Ok(Self { caller: ctx.caller, client: ctx.agent.client.clone(), project, action, deletes: ToolGroup::of(name) == ToolGroup::Delete, session_group: None, summary })
    }

    /// The question about a tool of an external server: what it does with the arguments is not known here.
    pub fn of_external(caller: Caller, action: &str, args: &Value) -> Self {
        Self { caller, client: None, project: None, action: action.to_string(), deletes: false, session_group: None, summary: ActionSummary::of_arguments(args, &SecretSet::default()) }
    }

    /// The changes that are asked about whatever the permission says, unless `allowed_by_setting`: an existing request would go to another server with some
    /// environment, and what the user types into it with it (`action_summary_addresses`), and what
    /// `SummaryWriter::changes_variables` and `always_ask` mark.
    pub(crate) fn of_moved_requests(ctx: &ToolContext, name: &str, args: &Value) -> Result<Option<Self>> {
        // In the chat a tool that deletes asks by itself (`confirm_delete`); an MCP agent's is asked about here.
        let deletes = name == DELETE_ENTRY && ctx.caller == Caller::Mcp;
        if !deletes && (ToolGroup::of(name) != ToolGroup::Write || name == "clear_cookies") {
            return Ok(None);
        }
        Ok(Some(Self::of_call(ctx, name, args)?).filter(Self::is_more_than_a_write))
    }

    /// For one of `of_moved_requests`: whether the setting "Agent approvals" answers it, all of it. Not when the certificate
    /// of the new address is not checked, when the address is not known, nor for what `always_ask` marks. What it does to
    /// variables is noted by the tool itself.
    pub(crate) fn allowed_by_setting(&self, ctx: &ToolContext, name: &str, args: &Value) -> Result<Option<MovedBySetting>> {
        let moves = self.summary.moves_requests;
        let collections: Vec<String> = if moves { collections_in(args).into_iter().collect() } else { Vec::new() };
        if self.summary.warns(TLS) || self.summary.always_ask || (moves && collections.is_empty()) {
            return Ok(None);
        }
        if self.summary.changes_variables && !edits_let_through(&ctx.workspace, &SetCall::of(ctx, name, args)?)? {
            return Ok(None);
        }
        for collection in &collections {
            if !defaults_of(&ctx.workspace, collection)?.let_through(&ApprovalPlace::moved_requests()) {
                return Ok(None);
            }
        }
        let risks = self.summary.lines.iter().any(|line| line.risk);
        let goes: Vec<&str> = self.summary.lines.iter().filter(|line| line.risk == risks).map(|line| line.text.as_str()).collect();
        Ok(Some(MovedBySetting { collections, what: self.action.clone(), why: one_line(&goes.join(" · "), 1_000) }))
    }

    fn is_more_than_a_write(&self) -> bool {
        self.summary.moves_requests || self.summary.changes_variables || self.summary.always_ask || self.summary.warns(TLS)
    }

    /// For a group set to Ask: whether the user can also allow all of it for the session. Not when this would be asked about
    /// all the same then.
    pub(crate) fn with_session_choice(self, ctx: &ToolContext, name: &str, args: &Value, group: ToolGroup) -> Result<Self> {
        let asked_anyway = || {
            let by_tool = self.summary.warns(SECRET_REPLACED) && !SetCall::of(ctx, name, args).and_then(|call| edits_let_through(&ctx.workspace, &call)).unwrap_or(false);
            anyhow::Ok(by_tool || (self.is_more_than_a_write() && self.allowed_by_setting(ctx, name, args)?.is_none()))
        };
        let possible = SessionAllows::is_possible(group) && !asked_anyway()?;
        Ok(Self { session_group: possible.then_some(group), ..self })
    }

    /// The secrets a yes to this call gives another value, when the user has read that; else the tool asks.
    pub(crate) fn replaced_secrets(&self, ctx: &ToolContext, name: &str, args: &Value) -> Result<Option<ReplacedSecrets>> {
        if [SET_VARIABLE, SET_VARIABLES].contains(&name) && self.summary.warns(SECRET_REPLACED) { replaced_secrets(ctx, &SetCall::of(ctx, name, args)?) } else { Ok(None) }
    }

    pub(crate) fn masked(&self, mask: &SecretSet) -> Self {
        Self { caller: self.caller, client: self.client.clone(), project: self.project.clone().map(|project| project.masked(mask)), action: mask.mask(&self.action), deletes: self.deletes, session_group: self.session_group, summary: self.summary.clone().masked(mask) }
    }

    /// After a yes, right before the call runs: fails when what was shown is not what would happen now.
    pub(crate) fn ensure_unchanged(&self, ctx: &ToolContext, name: &str, args: &Value) -> Result<()> {
        if summary_of_call(ctx, name, args)? == self.summary {
            return Ok(());
        }
        Err(changed_since(&self.action))
    }
}

/// A change of an address that is made without a question.
pub(crate) struct MovedBySetting {
    collections: Vec<String>,
    what: String,
    why: String,
}

impl MovedBySetting {
    /// Once it is done.
    pub fn note(self, ctx: &ToolContext) {
        if !self.collections.is_empty() {
            ctx.agent.note_by_setting();
        }
        for collection in self.collections {
            let (what, why, client) = (self.what.clone(), self.why.clone(), ctx.agent.client.clone());
            note_allowed_action(&ctx.workspace, AllowedAction { shown_place: collection.clone(), collection, place: ApprovalPlace::moved_requests(), what, why, caller: ctx.caller, client, in_call: true });
        }
    }
}

/// `action` was allowed and is not done: tells the user, and the agent with the error.
pub(crate) fn changed_since(action: &str) -> anyhow::Error {
    NOT_DONE.lock().unwrap_or_else(PoisonError::into_inner).push(action.to_string());
    anyhow!("refused: what this is about {CHANGED_SINCE}, so nothing was done. Read it again, then ask again if it is still wanted.")
}
