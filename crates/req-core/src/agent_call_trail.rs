//! What goes along with one tool call of an agent: who says to be calling, and what happens on the way that
//! the result does not tell (was the user asked, which log rows came of it). Nothing here decides: it says why the
//! answer was no, and binds a question to its call.

use crate::action_summary::ActionSummary;
use crate::api_tool_registry::ToolContext;
use crate::caller_policy::Caller;
use crate::mcp_call_target::OpenProjectForAgents;
use crate::question_fingerprint::fingerprint;
use crate::secret_mask::SecretSet;
use crate::send_gateway_types::SendQuestion;
use crate::shown_text::one_line;
use crate::staged_environments::StagedEnvironments;
use crate::workspace_store::Workspace;
use serde_json::Value;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// What became of a question to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserAnswer {
    Allowed,
    Denied,
    /// Nobody was there: a "no" the user has not given.
    TimedOut,
}

/// What became of a question whose time was up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unanswered {
    Gone,
    /// It stands in Approvals, where the user can allow the same call once.
    Kept,
}

thread_local! {
    static TIMED_OUT: Cell<Option<Unanswered>> = const { Cell::new(None) };
}

const REFUSED: &str = "refused by the user, do not retry";
const NOBODY: &str = "nobody answered in time";
const NOBODY_YET: &str = "nobody answered in time. The user can allow it in the app (Approvals > Allow next time), then repeat exactly the same call";

/// For the code that waits for the user: called before it answers "no" because the time was up. The question
/// functions only say yes or no, and they answer on the thread that asked.
pub fn note_timed_out() {
    TIMED_OUT.set(Some(Unanswered::Gone));
}

/// The same when the question was kept for the user (`one_time_pass::note_unanswered_question`).
pub fn note_timed_out_and_kept() {
    TIMED_OUT.set(Some(Unanswered::Kept));
}

/// Runs a function that asks the user. `None` = the answer was yes, else why not, in words for an agent.
pub(crate) fn not_allowed(ask: impl FnOnce() -> bool) -> Option<&'static str> {
    TIMED_OUT.set(None);
    if ask() {
        return None;
    }
    Some(match TIMED_OUT.get() {
        None => REFUSED,
        Some(Unanswered::Gone) => NOBODY,
        Some(Unanswered::Kept) => NOBODY_YET,
    })
}

/// `what` was not done, and `why`. The user knows why.
pub(crate) fn refusal_text(what: &str, why: &str, caller: Caller) -> String {
    if caller.is_agent() { format!("{what}: {why}") } else { what.to_string() }
}

/// The request log rows one call has led to; filled by the thread that writes them.
#[derive(Clone, Debug, Default)]
pub struct SentRows(Arc<Mutex<Vec<i64>>>);

impl SentRows {
    pub(crate) fn add(&self, row: i64) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(row);
    }

    pub(crate) fn first(&self) -> Option<i64> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).first().copied()
    }
}

#[derive(Clone, Debug, Default)]
pub struct AgentCall {
    /// What an MCP client calls itself (`mcp_client_sessions::client_label`).
    pub client: Option<String>,
    /// Tells the sessions of agents apart in the activity log.
    pub session: Option<String>,
    pub(crate) sent: SentRows,
    /// Hash of the tool and its arguments; empty = no call yet.
    call: String,
    /// What the chat has waiting for review: this call works with it as if it were applied.
    pub(crate) staged: StagedEnvironments,
    /// Of a call that works on the chat's review copy, which knows no secret and no approval: where they are.
    real_workspace: Option<Workspace>,
    /// What is open, for an MCP client; empty in the chat.
    projects: Arc<Vec<OpenProjectForAgents>>,
    /// Several are open and the call named none (`mcp_call_target::context_of_call`).
    pub(crate) names_no_project: bool,
    asked: Arc<Mutex<Option<UserAnswer>>>,
    summary: Arc<Mutex<Option<ActionSummary>>>,
    known_values: Arc<Mutex<Vec<String>>>,
    by_setting: Arc<AtomicBool>,
}

impl AgentCall {
    pub(crate) fn new(client: Option<String>, session: Option<String>) -> Self {
        Self { client, session, ..Default::default() }
    }

    pub(crate) fn with_staged(self, staged: StagedEnvironments) -> Self {
        Self { staged, ..self }
    }

    pub(crate) fn on_copy_of(self, workspace: &Workspace) -> Self {
        Self { real_workspace: Some(workspace.clone()), ..self }
    }

    /// The same agent, with nothing noted yet. A name that holds a secret's value is no name: it would be
    /// kept in logs and records. `secrets` = `None`: they cannot be read, so nobody knows.
    pub(crate) fn anew(&self, secrets: Option<&SecretSet>) -> Self {
        let client = self.client.clone().filter(|name| secrets.is_some_and(|secrets| secrets.find(name).is_none()));
        Self { projects: self.projects.clone(), names_no_project: self.names_no_project, ..Self::new(client, self.session.clone()).with_staged(self.staged.clone()) }
    }

    /// For the context of a call over MCP.
    pub fn among_projects(self, open: Vec<OpenProjectForAgents>) -> Self {
        Self { projects: Arc::new(open), ..self }
    }

    pub(crate) fn projects(&self) -> &[OpenProjectForAgents] {
        &self.projects
    }

    /// The answer to the questions of this call; a "no" outweighs a yes to another one.
    pub(crate) fn answer(&self) -> Option<UserAnswer> {
        *self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something the user could have been asked about was done without, by the setting "Agent approvals".
    pub(crate) fn note_by_setting(&self) {
        self.by_setting.store(true, Ordering::Relaxed);
    }

    pub(crate) fn was_by_setting(&self) -> bool {
        self.by_setting.load(Ordering::Relaxed)
    }

    /// What the call changes. The first one stays: it is what the user was shown.
    pub(crate) fn note_summary(&self, summary: &ActionSummary) {
        self.summary.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(|| summary.clone());
    }

    pub(crate) fn summary(&self) -> Option<ActionSummary> {
        self.summary.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The call gives a variable a value that is the secret `name` already.
    pub(crate) fn note_known_value(&self, name: &str, collection: Option<&str>) {
        let place = collection.map(|collection| format!(" of collection {collection}")).unwrap_or_default();
        self.known_values.lock().unwrap_or_else(PoisonError::into_inner).push(one_line(&format!("! Known value: already the secret {name}{place}"), usize::MAX));
    }

    /// Those as lines of `ActivityRow::summary`.
    pub(crate) fn known_values(&self) -> Option<String> {
        let known = self.known_values.lock().unwrap_or_else(PoisonError::into_inner);
        (!known.is_empty()).then(|| known.join("\n"))
    }

    /// Runs a function that asks the user and notes the answer.
    pub(crate) fn watch(&self, ask: impl FnOnce() -> bool) -> bool {
        let answer = match not_allowed(ask) {
            None => UserAnswer::Allowed,
            Some(REFUSED) => UserAnswer::Denied,
            // Stays noted: whoever asked for the send wants to say it too.
            Some(_) => UserAnswer::TimedOut,
        };
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.is_none_or(|before| before == UserAnswer::Allowed) {
            *asked = Some(answer);
        }
        answer == UserAnswer::Allowed
    }

    /// From now on it is about this call of a tool.
    pub(crate) fn of_call(self, tool: &str, args: &Value) -> Self {
        Self { call: fingerprint(&[tool.as_bytes(), args.to_string().as_bytes()]), ..self }
    }

    /// `question` as one of this call: the same send wanted by another call is another question.
    fn bound(&self, question: &SendQuestion) -> SendQuestion {
        let known = !self.call.is_empty() && !question.fingerprint.is_empty();
        let fingerprint = if known { fingerprint(&[self.call.as_bytes(), question.fingerprint.as_bytes()]) } else { String::new() };
        SendQuestion { fingerprint, ..question.clone() }
    }
}

impl ToolContext {
    /// Where the secrets and the user's approvals are: not in the chat's review copy.
    pub(crate) fn real_workspace(&self) -> &Workspace {
        self.agent.real_workspace.as_ref().unwrap_or(&self.workspace)
    }
}

/// `ctx` for one call: questions about sends (and with `deletes` those about deleting) are noted.
pub(crate) fn watched(ctx: &ToolContext, agent: AgentCall, deletes: bool) -> ToolContext {
    let (ask, by) = (ctx.confirm_send.clone(), agent.clone());
    let mut watched = ToolContext { confirm_send: Arc::new(move |question| by.watch(|| ask(&by.bound(question)))), ..ctx.clone() };
    if deletes {
        let (ask, by) = (ctx.confirm_delete.clone(), agent.clone());
        watched.confirm_delete = Arc::new(move |question| by.watch(|| ask(question)));
    }
    watched.agent = agent;
    watched
}

#[cfg(test)]
mod tests {
    use super::{AgentCall, NOBODY, NOBODY_YET, REFUSED, UserAnswer, not_allowed, note_timed_out, note_timed_out_and_kept};

    #[test]
    fn a_no_is_told_from_no_answer_also_from_outside() {
        let no = |note: fn()| {
            let call = AgentCall::default();
            // As a send does: it asks through the function that notes the answer for the log.
            let why = not_allowed(|| {
                call.watch(|| {
                    note();
                    false
                })
            });
            (why, call.answer())
        };
        assert_eq!(no(|| {}), (Some(REFUSED), Some(UserAnswer::Denied)));
        assert_eq!(no(note_timed_out), (Some(NOBODY), Some(UserAnswer::TimedOut)));
        assert_eq!(no(note_timed_out_and_kept), (Some(NOBODY_YET), Some(UserAnswer::TimedOut)));
        // Nothing of it is left for the next question.
        assert_eq!((no(|| {}).0, not_allowed(|| true)), (Some(REFUSED), None));
    }
}
