//! Runs one tool call of an agent and writes its row of the agent activity log. What a write changed is said
//! with the summary the user was or would be shown (`action_summary`), without its details. Every other text is a
//! name or a count (`agent_activity_text`). All are masked with all secrets of the workspace as they were before and
//! after the call, on one line and short. When a call held a secret's value, or the secrets cannot be
//! read, the row says nothing about what the call was about.

use crate::project_ref::ProjectKey;
use crate::shown_text::one_line;
use crate::agent_activity_log::{ActivityRow, EXTERNAL_GROUP};
use crate::agent_activity_text::{summary_of, target_of};
use crate::agent_environment_choice::IN_THE_ARGUMENT;
use crate::agent_call_trail::{AgentCall, UserAnswer, watched};
use crate::agent_tool_gate::UNREADABLE;
use crate::api_tool_registry::{ToolContext, default_registry};
use crate::app_paths::now_ms;
use crate::approvals_let_through::BY_SETTING;
use crate::caller_policy::Caller;
use crate::chat_outbound_redaction::workspace_secrets;
use crate::collection_environment_store::ENVIRONMENT_NOT_FOUND;
use crate::chat_write_session::STAGED_NOTE;
use crate::mcp_action_question::CHANGED_SINCE;
use crate::mcp_tool_permissions::{PERMISSION_DENIED, ToolGroup};
use crate::request_log_store::RequestLog;
use crate::secret_guess_guard::{GUESS_LOCKED, GUESS_REFUSED};
use crate::secret_mask::SecretSet;
use anyhow::Result;
use serde_json::Value;
use std::time::{Duration, Instant};

const MAX_TEXT_CHARS: usize = 200;

/// Where the change of a call can be taken back (`chat_change_journal`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UndoPlace {
    pub journal: String,
    pub turn: u64,
}

fn answer_text(answer: UserAnswer) -> &'static str {
    match answer {
        UserAnswer::Allowed => "allowed",
        UserAnswer::Denied => "denied",
        UserAnswer::TimedOut => "timed_out",
    }
}

/// Outcome and, for a refusal, the reason. The texts looked for are those the app itself writes.
fn outcome_of(result: &Result<Value>, answer: Option<UserAnswer>) -> (&'static str, Option<&'static str>) {
    let error = match result {
        Ok(value) if value["deleted"] == false || value["is_error"] == true => String::new(),
        Ok(value) if value["review"] == STAGED_NOTE => return ("proposed", None),
        // A run goes on without a request the user said no to.
        Ok(_) => return ("done", None),
        Err(error) => format!("{error:#}"),
    };
    let known = [(CHANGED_SINCE, "changed"), (GUESS_REFUSED, "secret_in_arguments"), (GUESS_LOCKED, "locked"), (UNREADABLE, "secrets_unreadable"), (PERMISSION_DENIED, "permission")];
    if let Some((_, reason)) = known.iter().find(|(text, _)| error.contains(text)) {
        return ("refused", Some(reason));
    }
    if error.ends_with(IN_THE_ARGUMENT) || error.starts_with(ENVIRONMENT_NOT_FOUND) {
        return ("refused", Some("environment"));
    }
    match answer {
        Some(UserAnswer::Denied) => return ("refused", Some("user_denied")),
        Some(UserAnswer::TimedOut) => return ("refused", Some("timed_out")),
        Some(UserAnswer::Allowed) | None => {}
    }
    if error.starts_with("Blocked:") {
        ("refused", Some("blocked_host"))
    } else if error.starts_with("Denied:") || error.starts_with("the policy of environment") {
        ("refused", Some("policy"))
    } else {
        ("failed", None)
    }
}

struct Texts<'a> {
    before: &'a SecretSet,
    after: &'a SecretSet,
}

impl Texts<'_> {
    /// The lines of `ActionSummary::stored`, each cleaned like the other texts but as long as it was shown.
    fn clean_lines(&self, text: &str) -> String {
        self.after.mask(&self.before.mask(text))
    }

    fn clean(&self, text: String) -> Option<String> {
        let masked = self.after.mask(&self.before.mask(&text));
        let line = one_line(&masked, usize::MAX);
        let short = match line.char_indices().nth(MAX_TEXT_CHARS) {
            Some((cut, _)) => format!("{}…", &line[..cut]),
            None => line,
        };
        (!short.is_empty()).then_some(short)
    }
}

/// `run` gets the context to work with: its questions and sends are noted. It returns the result and where
/// the change can be taken back.
pub(crate) fn recorded(ctx: &ToolContext, tool: &str, args: &Value, run: impl FnOnce(&ToolContext) -> (Result<Value>, Option<UndoPlace>)) -> Result<Value> {
    let (at_ms, started) = (now_ms(), Instant::now());
    let before = workspace_secrets(&ctx.workspace).ok();
    // The MCP server has asked about deleting before the tool runs; what it passes on is no question.
    let ctx = watched(ctx, ctx.agent.anew(before.as_ref()).of_call(tool, args), ctx.caller == Caller::Chat);
    let (result, undo) = run(&ctx);
    let Some(log) = &ctx.log else { return result };
    let AgentCall { client, session, .. } = ctx.agent.clone();
    let answer = ctx.agent.answer();
    let (outcome, reason) = outcome_of(&result, answer);
    let (name, group) = if default_registry().get(tool).is_some() { (tool, ToolGroup::of(tool).label()) } else { ("unknown tool", EXTERNAL_GROUP) };
    let undo = undo.filter(|_| ctx.caller == Caller::Chat || outcome == "done");
    let mut row = ActivityRow {
        project: Some(ProjectKey::of(&ctx.workspace)),
        at_ms,
        duration_ms: started.elapsed().as_millis() as u64,
        caller: ctx.caller.to_string(),
        client,
        session,
        journal: undo.as_ref().map(|undo| undo.journal.clone()),
        turn: undo.map(|undo| undo.turn),
        tool: name.to_string(),
        group: group.to_string(),
        outcome: outcome.to_string(),
        reason: reason.map(String::from),
        asked: answer.map(answer_text).or_else(|| ctx.agent.was_by_setting().then_some(BY_SETTING)).map(String::from),
        ..Default::default()
    };
    // Read again: the call may have stored a secret, or captured one.
    let after = workspace_secrets(&ctx.workspace).ok();
    if let (Some(before), Some(after)) = (&before, &after) {
        let texts = Texts { before, after };
        let good = result.as_ref().ok();
        if let Some((server, tool)) = tool.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
            (row.tool, row.target) = (texts.clean(tool.to_string()).unwrap_or(row.tool), texts.clean(format!("MCP server {server}")));
        } else if !matches!(reason, Some("secret_in_arguments" | "locked")) {
            let (target, item) = target_of(tool, args, good);
            (row.target, row.item) = (target.and_then(|text| texts.clean(text)), item.and_then(|text| texts.clean(text)));
            // What the user was asked about stays readable whatever came of it.
            let told = matches!(outcome, "done" | "proposed");
            row.summary = ctx.agent.summary().filter(|_| told || answer.is_some()).and_then(|summary| summary.stored()).map(|text| texts.clean_lines(&text));
            row.summary = row.summary.or_else(|| summary_of(tool, args, good).filter(|_| told).and_then(|text| texts.clean(text)));
            // Whatever came of the call. The agent is not told which secret it was, and no agent reads this log.
            if let Some(known) = ctx.agent.known_values() {
                row.summary = Some(row.summary.into_iter().chain([texts.clean_lines(&known)]).collect::<Vec<_>>().join("\n"));
            }
        }
        row.run_id = good.filter(|_| tool == "run_collection").and_then(|report| report["id"].as_str()).map(String::from);
    }
    log.append_activity(row, ctx.agent.sent.clone());
    result
}

/// An MCP call that named no open project, or not which of several. Nothing in the row comes from the agent, not even the
/// name of its client: with no project there are no secrets to look for in it. `tool`: of the registry.
pub(crate) fn record_without_project(log: &RequestLog, tool: &str, at_ms: u64, took: Duration) {
    let row = ActivityRow {
        at_ms,
        duration_ms: took.as_millis() as u64,
        caller: Caller::Mcp.to_string(),
        tool: tool.to_string(),
        group: ToolGroup::of(tool).label().to_string(),
        outcome: "refused".to_string(),
        reason: Some("project".to_string()),
        ..Default::default()
    };
    log.append_activity(row, Default::default());
}

#[cfg(test)]
mod tests {
    use super::outcome_of;
    use crate::agent_call_trail::UserAnswer;
    use anyhow::anyhow;
    use serde_json::json;

    #[test]
    fn a_refusal_is_told_from_a_failure() {
        let failed = |text: &str, answer| outcome_of(&Err(anyhow!("{text}")), answer);
        assert_eq!(failed("Denied: the policy of environment \"dev\" does not let mcp send requests. Nothing was sent.", None), ("refused", Some("policy")));
        assert_eq!(failed("the policy of environment prod does not let mcp send requests, so it can't make a panel", None), ("refused", Some("policy")));
        assert_eq!(failed("Blocked: secret \"token\" may only be sent to ...", None), ("refused", Some("blocked_host")));
        assert_eq!(failed("Denied: the send was not confirmed", Some(UserAnswer::TimedOut)), ("refused", Some("timed_out")));
        assert_eq!(failed("connection refused", Some(UserAnswer::Allowed)), ("failed", None));
        assert_eq!(outcome_of(&Ok(json!({"deleted": false})), Some(UserAnswer::Denied)), ("refused", Some("user_denied")));
        assert_eq!(outcome_of(&Ok(json!({"results": []})), Some(UserAnswer::Denied)), ("done", None));
        assert_eq!(outcome_of(&Ok(json!({"text": "", "is_error": true})), None), ("failed", None));
    }
}
