use super::{Pending, Question, allow_questions_of, deny_questions_of, early_answer};
use req_core::mcp_tool_permissions::ToolGroup;
use req_core::caller_policy::Caller;
use req_core::mcp_action_question::ActionQuestion;
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::send_gateway::{QuestionPurpose, SendQuestion};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

fn project(root: &str) -> ProjectRef {
    // Masked, as in a question about a folder that is called like a secret.
    ProjectRef { name: "{{name}}".into(), root: root.into() }
}

fn send(root: &str) -> Question {
    Question::Send(SendQuestion {
        caller: Caller::Mcp,
        client: None,
        project: project(root),
        method: "GET".into(),
        url: "https://api.test/".into(),
        collection: None,
        environment: None,
        environment_remark: None,
        item_path: None,
        details: Default::default(),
        purpose: QuestionPurpose::Send,
        fingerprint: String::new(),
    })
}

fn action(project: Option<ProjectRef>) -> Question {
    Question::Action(ActionQuestion { caller: Caller::Mcp, client: None, project, action: "Delete shop/login".into(), deletes: true, session_group: None, summary: Default::default() })
}

#[test]
fn a_cancelled_call_does_not_use_up_what_was_allowed() {
    let (stopped, goes_on) = (AtomicBool::new(true), AtomicBool::new(false));
    assert_eq!(early_answer(Some(&stopped), || panic!("looked for a yes")), Some(false));
    assert_eq!([early_answer(Some(&goes_on), || true), early_answer(None, || true), early_answer(None, || false)], [Some(true), Some(true), None]);
}

#[test]
fn leaving_one_project_denies_only_its_questions() {
    let mut queue = VecDeque::new();
    let mut ask = |id: u64, question: Question| -> Receiver<bool> {
        let (reply, answer) = channel();
        queue.push_back(Pending { id, question, countdown: Default::default(), shown_at: None, reply, gone: Default::default() });
        answer
    };
    let (left, stays) = ("C:/work/shop", "C:/work/billing");
    let denied = [ask(1, send(left)), ask(3, send("c:/WORK/shop/")), ask(5, action(Some(project(left))))];
    let waiting = [ask(2, send(stays)), ask(4, action(Some(project(stays)))), ask(6, action(None))];
    deny_questions_of(&mut queue, &ProjectKey::of_dir(Path::new(left)));
    assert_eq!(denied.map(|answer| answer.try_recv()), [Ok(false); 3]);
    assert_eq!(waiting.map(|answer| answer.try_recv()), [Err(TryRecvError::Empty); 3]);
    assert_eq!(queue.iter().map(|pending| pending.id).collect::<Vec<_>>(), [2, 4, 6]);
}

#[test]
fn a_session_yes_answers_only_what_it_covers() {
    let write = |root: &str, caller, session_group| Question::Action(ActionQuestion { caller, client: None, project: Some(project(root)), action: "Create shop/a".into(), deletes: false, session_group, summary: Default::default() });
    let (here, group) = ("C:/work/shop", Some(ToolGroup::Write));
    let mut queue = VecDeque::new();
    let mut ask = |question: Question| -> Receiver<bool> {
        let (reply, answer) = channel();
        queue.push_back(Pending { id: 1, question, countdown: Default::default(), shown_at: None, reply, gone: Default::default() });
        answer
    };
    let allowed = ask(write(here, Caller::Mcp, group));
    // Another project, another group, one that is asked about in every setting, the chat, and a send.
    let waiting = [ask(write("C:/work/billing", Caller::Mcp, group)), ask(write(here, Caller::Mcp, Some(ToolGroup::Delete))), ask(write(here, Caller::Mcp, None)), ask(write(here, Caller::Chat, group)), ask(send(here))];
    allow_questions_of(&mut queue, &(ProjectKey::of_dir(Path::new(here)), ToolGroup::Write));
    assert_eq!(allowed.try_recv(), Ok(true));
    assert_eq!(waiting.map(|answer| answer.try_recv()), [Err(TryRecvError::Empty); 5]);
}
