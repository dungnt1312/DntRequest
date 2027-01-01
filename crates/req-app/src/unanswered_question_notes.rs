//! A question whose time was up is kept with all it said, so that the user can still read it in Approvals and allow the
//! same call once (`req_core::one_time_pass`). Before a question is shown, such a yes is looked for.

use crate::send_question_queue::Question;
use crate::send_question_rows::question_text;
use req_core::approvals_inbox::{ShownRow, note_unanswered_question};
use req_core::error_log::note_error;
use req_core::one_time_pass::take_pass;
use req_core::text_diff::DiffKind;
use req_core::workspace_store::Workspace;

/// The project the question is about, whichever is open by now.
fn workspace_of(question: &Question) -> Option<Workspace> {
    let root = match question {
        Question::Send(question) => &question.project.root,
        Question::Action(question) => &question.project.as_ref()?.root,
        // The user's own.
        Question::Host(_) => return None,
    };
    // Opening a folder that is gone would make it again.
    if !root.is_dir() {
        return None;
    }
    Workspace::open(root).inspect_err(|err| note_error("couldn't open the project of a question", err.as_ref())).ok()
}

/// Everything the prompt says, the part behind "Show details" included.
fn shown_rows(question: &Question) -> Vec<ShownRow> {
    let text = question_text(question);
    let row = |label: &str, text: String, risk: bool| ShownRow { label: label.to_string(), text, risk };
    let mut rows: Vec<ShownRow> = text.rows.into_iter().map(|(label, value)| row(label, value, false)).collect();
    if let Some(note) = text.note {
        rows.push(row("Note", note.to_string(), true));
    }
    let summary = text.summary.unwrap_or_default();
    rows.extend(summary.lines.into_iter().map(|line| row(line.label, line.text, line.risk)));
    rows.extend(summary.details.into_iter().map(|line| {
        let mark = match line.kind {
            DiffKind::Added => "+ ",
            DiffKind::Removed => "- ",
            DiffKind::Same => "",
        };
        row("", format!("{mark}{}", line.text), false)
    }));
    rows
}

/// Nobody answered. Returns whether the user can allow the same call later.
pub(crate) fn note_unanswered(question: &Question) -> bool {
    let Some(ws) = workspace_of(question) else { return false };
    let noted = match question {
        Question::Send(asked) => note_unanswered_question(&ws, asked, shown_rows(question)),
        Question::Action(asked) => note_unanswered_question(&ws, asked, shown_rows(question)),
        Question::Host(_) => return false,
    };
    noted.unwrap_or_else(|err| {
        note_error("couldn't note the unanswered question", err.as_ref());
        false
    })
}

/// Whether the user has allowed exactly this in Approvals; that yes is used up.
pub(crate) fn was_allowed_before(question: &Question) -> bool {
    if !question.caller().is_agent() {
        return false;
    }
    let Some(ws) = workspace_of(question) else { return false };
    match question {
        Question::Send(asked) => take_pass(&ws, asked),
        Question::Action(asked) => take_pass(&ws, asked),
        Question::Host(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::shown_rows;
    use crate::send_question_queue::Question;
    use req_core::caller_policy::Caller;
    use req_core::mcp_action_question::ActionQuestion;
    use req_core::project_ref::ProjectRef;

    #[test]
    fn what_is_kept_says_all_the_prompt_said() {
        let summary = req_core::action_summary::sample(&[("URL", "https://new.test", false), ("TLS", "off", true)]);
        let project = Some(ProjectRef { name: "work".into(), root: "C:/work".into() });
        let rows = shown_rows(&Question::Action(ActionQuestion { caller: Caller::Mcp, client: None, project, action: "Save shop/a".into(), deletes: false, session_group: None, summary }));
        let shown: Vec<(&str, &str, bool)> = rows.iter().map(|row| (row.label.as_str(), row.text.as_str(), row.risk)).collect();
        assert_eq!(shown, [("Project", "work", false), ("Caller", "MCP agent", false), ("Action", "Save shop/a", false), ("TLS", "off", true), ("URL", "https://new.test", false)]);
    }
}
