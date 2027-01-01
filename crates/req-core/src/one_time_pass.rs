//! A question of an agent that nobody answered in time, kept for the user, and "Allow next time": exactly the same call
//! then passes once without a question. The pass is bound to the caller, the project, the tool with its arguments and
//! all the question was about; it ends when it is used, after a day, or when the user dismisses it. It answers a question
//! and nothing else, so what is denied stays denied. For the UI only: no tool, command line option or file reaches it.

use crate::app_paths::now_ms;
use crate::approvals_inbox::{PendingItem, PendingKind};
use crate::approvals_inbox_records::{UnansweredQuestion, edit_records, note_unanswered, read_records};
use crate::mcp_action_question::ActionQuestion;
use crate::question_fingerprint::fingerprint;
use crate::send_gateway_types::{QuestionPurpose, SendQuestion};
use crate::workspace_store::Workspace;
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

const PASS_MS: u64 = 24 * 60 * 60 * 1000;
/// A question of more lines is not kept as a whole, so it cannot be allowed later.
const MAX_SHOWN_ROWS: usize = 400;

/// One line of what the user was asked. Masked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShownRow {
    pub label: String,
    pub text: String,
    /// A warning.
    pub risk: bool,
}

/// A question, whatever it is about.
#[derive(Clone, Copy)]
pub enum AskedQuestion<'a> {
    Send(&'a SendQuestion),
    Action(&'a ActionQuestion),
}

impl<'a> From<&'a SendQuestion> for AskedQuestion<'a> {
    fn from(question: &'a SendQuestion) -> Self {
        Self::Send(question)
    }
}

impl<'a> From<&'a ActionQuestion> for AskedQuestion<'a> {
    fn from(question: &'a ActionQuestion) -> Self {
        Self::Action(question)
    }
}

impl AskedQuestion<'_> {
    /// What a pass for it is bound to. `None` = there can be none. Of what is shown, the parts that differ every time (a
    /// path with a made up value) are left out: the request they come from is in the fingerprint.
    fn key(&self) -> Option<String> {
        match self {
            Self::Send(q) if q.caller.is_agent() && !q.fingerprint.is_empty() => {
                let d = &q.details;
                let place = format!("{:?}", (&q.collection, &q.environment, &q.item_path, &q.purpose, &q.method));
                let goes = format!("{:?}", (&d.destination, &d.proxy, d.tls_unverified, &d.client_certificate, &d.sent_by));
                let carries = format!("{:?}", (&d.secrets, &d.cookies, &d.header_names, &d.files, &d.hidden_files, &d.captures, &d.hooks));
                Some(fingerprint(&[b"send", q.caller.to_string().as_bytes(), q.project.key().as_str().as_bytes(), q.fingerprint.as_bytes(), place.as_bytes(), goes.as_bytes(), carries.as_bytes()]))
            }
            // The state is of the tool, its arguments and all the change is based on.
            Self::Action(q) if q.caller.is_agent() && !q.summary.state().is_empty() => {
                let project = q.project.as_ref()?.key();
                let shown = format!("{:?}{:?}", q.summary.lines, q.summary.details);
                Some(fingerprint(&[b"action", q.caller.to_string().as_bytes(), project.as_str().as_bytes(), q.summary.state().as_bytes(), q.action.as_bytes(), shown.as_bytes()]))
            }
            _ => None,
        }
    }

    /// As it stands in the inbox. `None` = not of an agent, or about no project.
    fn record(&self) -> Option<UnansweredQuestion> {
        let blank = UnansweredQuestion { caller: self.caller(), client: None, collection: None, environment: None, item_path: None, folder: false, what: String::new(), destination: String::new(), key: None, shown: Vec::new(), pass_until_ms: None };
        match self {
            _ if !self.caller().is_agent() => None,
            Self::Send(q) => {
                let (what, item_path, folder) = match &q.purpose {
                    QuestionPurpose::Run { requests, .. } => (format!("Run {} ({} requests)", q.url, requests.len()), Some(q.url.clone()), true),
                    QuestionPurpose::ReplaceSecret { name } => (format!("Give the secret \"{name}\" another value"), q.item_path.clone(), false),
                    QuestionPurpose::ReplaceSecrets { names } => (format!("Give the secrets {} other values", names.join(", ")), q.item_path.clone(), false),
                    QuestionPurpose::Send | QuestionPurpose::Schedule { .. } => (format!("{} {}", q.method, q.url), q.item_path.clone(), false),
                };
                Some(UnansweredQuestion { client: q.client.clone(), collection: q.collection.clone(), environment: q.environment.clone(), item_path, folder, what, destination: q.details.destination.clone(), ..blank })
            }
            Self::Action(q) => {
                q.project.as_ref()?;
                Some(UnansweredQuestion { client: q.client.clone(), what: q.action.clone(), ..blank })
            }
        }
    }

    fn caller(&self) -> crate::caller_policy::Caller {
        match self {
            Self::Send(q) => q.caller,
            Self::Action(q) => q.caller,
        }
    }
}

/// The prompt closed itself with "no". `shown`: what it said, all of it. Returns whether the user can allow the same call
/// later. Only what an agent asked is noted.
pub fn note_unanswered_question<'a>(ws: &Workspace, question: impl Into<AskedQuestion<'a>>, shown: Vec<ShownRow>) -> Result<bool> {
    let question = question.into();
    let Some(record) = question.record() else { return Ok(false) };
    let key = question.key().filter(|_| !shown.is_empty() && shown.len() <= MAX_SHOWN_ROWS);
    let shown = if key.is_some() { shown } else { Vec::new() };
    let can_be_allowed = key.is_some();
    note_unanswered(ws, UnansweredQuestion { key, shown, ..record })?;
    Ok(can_be_allowed)
}

impl UnansweredQuestion {
    /// Until when the user has allowed it; `None` = not, or no longer.
    pub(crate) fn allowed_until(&self, now: u64) -> Option<u64> {
        // More than a day ahead: the clock was set back.
        self.pass_until_ms.filter(|until| (now + 1..=now + PASS_MS).contains(until))
    }

    fn passes(&self, key: &str, now: u64) -> bool {
        self.key.as_deref() == Some(key) && self.allowed_until(now).is_some()
    }
}

/// "Allow next time" was pressed below the text of the question.
pub fn allow_next_time(ws: &Workspace, item: &PendingItem) -> Result<()> {
    let PendingKind::UnansweredQuestion { id, question: Some(_), .. } = &item.kind else { bail!("this entry cannot be allowed") };
    let mut found = false;
    edit_records(ws, |records| {
        if let Some(noted) = records.unanswered.iter_mut().find(|noted| noted.id == *id && noted.what.key.is_some()) {
            noted.what.pass_until_ms = Some(now_ms() + PASS_MS);
            found = true;
        }
    })?;
    ensure!(found, "this question is not listed any more");
    Ok(())
}

/// Before the user is asked: whether they have allowed exactly this. Uses the pass up. When that cannot be written, the
/// user is asked.
pub fn take_pass<'a>(ws: &Workspace, question: impl Into<AskedQuestion<'a>>) -> bool {
    let Some(key) = question.into().key() else { return false };
    let now = now_ms();
    if !read_records(ws).is_ok_and(|records| records.unanswered.iter().any(|noted| noted.what.passes(&key, now))) {
        return false;
    }
    let mut taken = false;
    // Looked for again under the lock: two calls at once cannot both have it.
    let written = edit_records(ws, |records| {
        let before = records.unanswered.len();
        records.unanswered.retain(|noted| !noted.what.passes(&key, now));
        taken = records.unanswered.len() < before;
    });
    written.is_ok() && taken
}

#[cfg(test)]
mod tests {
    use super::{AskedQuestion, PASS_MS};
    use crate::caller_policy::Caller;
    use crate::mcp_action_question::ActionQuestion;
    use crate::project_ref::ProjectRef;
    use crate::send_gateway_types::{QuestionPurpose, SendQuestion};

    #[test]
    fn a_pass_is_bound_to_the_caller_the_project_and_the_call() {
        let ask = |caller, root: &str, call: &str| SendQuestion {
            caller,
            client: None,
            project: ProjectRef::of_root(root.as_ref()),
            method: "GET".into(),
            url: "https://api.test/".into(),
            collection: None,
            environment: None,
            environment_remark: None,
            item_path: None,
            details: Default::default(),
            purpose: QuestionPurpose::Send,
            fingerprint: call.into(),
        };
        let key = |question: SendQuestion| AskedQuestion::from(&question).key();
        let asked = key(ask(Caller::Mcp, "C:/work", "one"));
        assert!(asked.is_some());
        assert_eq!(asked, key(ask(Caller::Mcp, "C:/work", "one")));
        for other in [ask(Caller::Chat, "C:/work", "one"), ask(Caller::Mcp, "C:/other", "one"), ask(Caller::Mcp, "C:/work", "two")] {
            assert_ne!(asked, key(other));
        }
        assert!(key(ask(Caller::User, "C:/work", "one")).is_none() && key(ask(Caller::Mcp, "C:/work", "")).is_none());
    }

    #[test]
    fn a_pass_ends_after_a_day_and_does_not_outlive_a_clock_set_back() {
        let question = ActionQuestion { caller: Caller::Mcp, client: None, project: Some(crate::project_ref::ProjectRef::of_root("C:/work".as_ref())), action: "Create shop/a".into(), deletes: false, session_group: None, summary: Default::default() };
        let asked = AskedQuestion::from(&question);
        assert!(asked.key().is_none(), "nothing was worked out for it");
        let mut record = asked.record().unwrap();
        assert_eq!(record.allowed_until(1), None);
        let given = 10 * PASS_MS;
        record.pass_until_ms = Some(given + PASS_MS);
        assert_eq!([given, given + PASS_MS - 1, given + PASS_MS, given - 1].map(|now| record.allowed_until(now).is_some()), [true, true, false, false]);
        record.key = Some("k".into());
        assert!(record.passes("k", given) && !record.passes("other", given) && !record.passes("k", given + PASS_MS));
    }
}
