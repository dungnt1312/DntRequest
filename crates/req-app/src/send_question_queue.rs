//! Questions waiting for the user ("may this request be sent?", "may this agent do that?"), from
//! the editor, the AI chat and the MCP server alike: one queue, one prompt. `confirmer` builds the
//! `confirm_send` closure and `action_confirmer` the one for other actions; both block the caller.

use crate::mcp_runtime::McpRuntime;
use crate::send_question_key_guard::KeyGuard;
use crate::send_question_keys::{Extras, KeyChoice};
use crate::send_question_wait::{Answer, Countdown, wait_for_answer};
use crate::unanswered_question_notes::{note_unanswered, was_allowed_before};
use gpui_kit::*;
use req_core::agent_call_trail::{note_timed_out, note_timed_out_and_kept};
use req_core::approvals_inbox::{HostToAllow, allow_shown_host};
use req_core::caller_policy::Caller;
use req_core::mcp_action_question::{ActionQuestion, ConfirmAction};
use req_core::mcp_call_target::with_label;
use req_core::mcp_tool_permissions::ToolGroup;
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::send_gateway::{ConfirmSend, SendQuestion};
use req_core::workspace_store::Workspace;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

/// A click on "Allow" is ignored this long after a question appears, so one meant for the previous one
/// cannot approve the next.
const ARM_AFTER: Duration = Duration::from_millis(400);

/// What Up and Down move the text by: about two lines.
const SCROLL_STEP: f32 = 40.;

#[derive(Clone)]
pub(crate) enum Question {
    Send(SendQuestion),
    /// The user pressed "Allow host".
    Host(HostToAllow),
    Action(ActionQuestion),
}

impl Question {
    pub fn caller(&self) -> Caller {
        match self {
            Question::Send(q) => q.caller,
            Question::Host(_) => Caller::User,
            Question::Action(q) => q.caller,
        }
    }

    /// `None` = the tool of an external server, which is about no project.
    fn project(&self) -> Option<ProjectKey> {
        match self {
            Question::Send(q) => Some(q.project.key()),
            Question::Host(host) => Some(host.project.key()),
            Question::Action(q) => q.project.as_ref().map(ProjectRef::key),
        }
    }

    /// Projects with equal folder names are told apart in the prompt.
    fn label_project(&mut self, cx: &App) {
        let project = match self {
            Question::Send(q) => Some(&mut q.project),
            Question::Host(host) => Some(&mut host.project),
            Question::Action(q) => q.project.as_mut(),
        };
        if let Some(project) = project {
            with_label(project, &crate::open_projects::known_roots(cx));
        }
    }

    fn extras(&self) -> Extras {
        Extras { details: matches!(self, Question::Action(q) if !q.summary.details.is_empty()), session: self.session().is_some() }
    }

    /// What "Allow for this session" would allow; `None` = there is no such button.
    pub fn session(&self) -> Option<(ProjectKey, ToolGroup)> {
        let Question::Action(question) = self else { return None };
        Some((question.project.as_ref()?.key(), question.session_group.filter(|_| question.caller == Caller::Mcp)?))
    }
}

/// What the user pressed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Choice {
    Deny,
    Allow,
    /// This one and the others of its group in its project.
    AllowSession,
}

pub(crate) struct Pending {
    pub id: u64,
    pub question: Question,
    pub countdown: Countdown,
    shown_at: Option<Instant>,
    reply: Sender<bool>,
    /// Set by the sending thread once it stopped waiting.
    gone: Arc<AtomicBool>,
}

struct Asked {
    question: Question,
    countdown: Countdown,
    reply: Sender<bool>,
    gone: Arc<AtomicBool>,
}

/// A new question arrived (the window flashes for those the user did not start).
pub struct QuestionArrived(pub Caller);

pub struct SendPrompts {
    pub(crate) queue: VecDeque<Pending>,
    next_id: u64,
    ticking: bool,
    /// The keyboard is here while a question is open, so no text input behind it gets typing.
    pub(crate) focus: FocusHandle,
    focus_return: Option<FocusHandle>,
    /// What the keyboard is on, and whether keys count yet.
    pub(crate) keys: KeyGuard,
    /// The text of the open question.
    pub(crate) scroll: ScrollHandle,
    /// "Show details" was pressed for the open question.
    pub(crate) details: bool,
}

impl EventEmitter<QuestionArrived> for SendPrompts {}

struct SendPromptsGlobal {
    ask: async_channel::Sender<Asked>,
    prompts: Entity<SendPrompts>,
}

impl Global for SendPromptsGlobal {}

pub fn init(cx: &mut App) {
    let prompts = cx.new(|cx| SendPrompts { queue: VecDeque::new(), next_id: 0, ticking: false, focus: cx.focus_handle(), focus_return: None, keys: KeyGuard::new(Instant::now()), scroll: ScrollHandle::new(), details: false });
    let (ask, asked) = async_channel::unbounded::<Asked>();
    let weak = prompts.downgrade();
    cx.spawn(async move |cx| {
        while let Ok(asked) = asked.recv().await {
            if weak.update(cx, |prompts, cx| prompts.push(asked, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
    // Before any shortcut or view sees the key.
    let weak = prompts.downgrade();
    cx.intercept_keystrokes(move |event, _, cx| {
        if weak.update(cx, |prompts, cx| prompts.take_key(&event.keystroke, cx)).unwrap_or(false) {
            cx.stop_propagation();
        }
    })
    .detach();
    cx.set_global(SendPromptsGlobal { ask, prompts });
}

/// The entity to place in the window.
pub fn entity(cx: &App) -> Entity<SendPrompts> {
    cx.global::<SendPromptsGlobal>().prompts.clone()
}

/// For `SendContext` / `ToolContext`: blocks the calling (background) thread until the user
/// answers. Refuses when nobody can be asked, 60 s after the question was shown, or once `cancel` is set. What the user has
/// allowed in Approvals passes without a question.
pub fn confirmer(cx: &App, cancel: Option<Arc<AtomicBool>>) -> ConfirmSend {
    let asker = asker(cx, cancel);
    Arc::new(move |question| asker(Question::Send(question.clone())))
}

/// The same for MCP permissions set to Ask and for tools flagged "Ask before calling".
pub fn action_confirmer(cx: &App, cancel: Option<Arc<AtomicBool>>) -> ConfirmAction {
    let asker = asker(cx, cancel);
    Arc::new(move |question| asker(Question::Action(question.clone())))
}

/// For "Allow host", wherever it stands: shows the user what a yes means and stores the yes. `false` = the
/// answer was no. Blocks like the others, so call it off the UI thread.
pub fn host_allower(cx: &App) -> impl Fn(&Workspace, &HostToAllow) -> anyhow::Result<bool> + Send + use<> {
    let asker = asker(cx, None);
    move |ws, host| {
        if !asker(Question::Host(host.clone())) {
            return Ok(false);
        }
        allow_shown_host(ws, host)?;
        Ok(true)
    }
}

/// The answer that needs no question. A call that was cancelled gets a no and leaves what the user allowed for the next one.
fn early_answer(cancel: Option<&AtomicBool>, was_allowed: impl FnOnce() -> bool) -> Option<bool> {
    if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
        return Some(false);
    }
    was_allowed().then_some(true)
}

fn asker(cx: &App, cancel: Option<Arc<AtomicBool>>) -> impl Fn(Question) -> bool + Send + Sync + use<> {
    let ask = cx.global::<SendPromptsGlobal>().ask.clone();
    move |question| {
        if let Some(answer) = early_answer(cancel.as_deref(), || was_allowed_before(&question)) {
            return answer;
        }
        let (reply, answer) = channel();
        let gone = Arc::new(AtomicBool::new(false));
        let countdown = Countdown::default();
        if ask.send_blocking(Asked { question: question.clone(), countdown: countdown.clone(), reply, gone: gone.clone() }).is_err() {
            return false;
        }
        let allowed = wait_for_answer(&answer, cancel.as_deref(), &countdown);
        gone.store(true, Ordering::Relaxed);
        if allowed == Answer::TimedOut {
            if note_unanswered(&question) { note_timed_out_and_kept() } else { note_timed_out() }
        }
        allowed == Answer::Allowed
    }
}

fn deny_questions_of(queue: &mut VecDeque<Pending>, project: &ProjectKey) {
    queue.retain(|pending| {
        let stays = pending.question.project().as_ref() != Some(project);
        if !stays {
            // The sender may have given up meanwhile; then there is nobody to tell.
            let _ = pending.reply.send(false);
        }
        stays
    });
}

/// Says yes to the waiting questions that would not be asked any more.
fn allow_questions_of(queue: &mut VecDeque<Pending>, allowed: &(ProjectKey, ToolGroup)) {
    queue.retain(|pending| {
        let stays = pending.question.session().as_ref() != Some(allowed);
        if !stays {
            let _ = pending.reply.send(true);
        }
        stays
    });
}

impl SendPrompts {
    fn push(&mut self, asked: Asked, cx: &mut Context<Self>) {
        let Asked { mut question, countdown, reply, gone } = asked;
        question.label_project(cx);
        self.next_id += 1;
        let caller = question.caller();
        self.queue.push_back(Pending { id: self.next_id, question, countdown, shown_at: None, reply, gone });
        self.mark_front();
        self.tick(cx);
        cx.emit(QuestionArrived(caller));
        cx.notify();
    }

    fn mark_front(&mut self) {
        if let Some(front) = self.queue.front_mut().filter(|front| front.shown_at.is_none()) {
            let now = Instant::now();
            front.shown_at = Some(now);
            front.countdown.start(now);
            self.keys = KeyGuard::new(now);
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.details = false;
        }
    }

    /// True when the key was meant for the open question (all but Alt+F4 are).
    fn take_key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(front) = self.queue.front() else { return false };
        let id = front.id;
        match self.keys.key(stroke, front.question.extras(), Instant::now()) {
            KeyChoice::PassOn => return false,
            KeyChoice::Nothing | KeyChoice::Move(_) => {}
            KeyChoice::ToggleDetails => self.details = !self.details,
            KeyChoice::Scroll(step) => {
                let y = self.scroll.offset().y - px(f32::from(step) * SCROLL_STEP);
                self.scroll.set_offset(point(px(0.), y.clamp(-self.scroll.max_offset().y, px(0.))));
            }
            KeyChoice::Allow => self.answer(id, Choice::Allow, cx),
            KeyChoice::AllowSession => self.answer(id, Choice::AllowSession, cx),
            KeyChoice::Deny => self.answer(id, Choice::Deny, cx),
        }
        cx.notify();
        true
    }

    /// Takes the keyboard while a question is open and gives it back afterwards.
    pub(crate) fn sync_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.queue.is_empty() {
            if let Some(back) = self.focus_return.take() {
                window.focus(&back, cx);
            }
        } else if !self.focus.is_focused(window) {
            if self.focus_return.is_none() {
                self.focus_return = window.focused(cx);
            }
            let focus = self.focus.clone();
            window.focus(&focus, cx);
        }
    }

    /// The window is closing: every open question is answered with "no".
    pub(crate) fn deny_all(&mut self, cx: &mut Context<Self>) {
        while let Some(id) = self.queue.front().map(|p| p.id) {
            self.answer(id, Choice::Deny, cx);
        }
    }

    /// No panel shows the project any more: its questions are answered with "no", those of others stay.
    pub(crate) fn deny_project(&mut self, project: &ProjectKey, cx: &mut Context<Self>) {
        deny_questions_of(&mut self.queue, project);
        self.mark_front();
        cx.notify();
    }

    /// Keeps the countdown moving and drops questions nobody waits for any more.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.ticking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let more = this.update(cx, |this, cx| {
                    let now = Instant::now();
                    this.queue.retain(|p| !p.gone.load(Ordering::Relaxed) && !p.countdown.is_over(now));
                    this.mark_front();
                    this.ticking = !this.queue.is_empty();
                    cx.notify();
                    this.ticking
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn answer(&mut self, id: u64, choice: Choice, cx: &mut Context<Self>) {
        let Some(index) = self.queue.iter().position(|p| p.id == id) else { return };
        if choice != Choice::Deny && self.queue[index].shown_at.is_none_or(|at| at.elapsed() < ARM_AFTER) {
            return;
        }
        if let Some(pending) = self.queue.remove(index) {
            // The sender may have given up meanwhile; then there is nobody to tell.
            let _ = pending.reply.send(choice != Choice::Deny);
            if let Some(allowed) = pending.question.session().filter(|_| choice == Choice::AllowSession) {
                cx.global::<McpRuntime>().session_allows.allow_for_session(allowed.0.clone(), allowed.1);
                allow_questions_of(&mut self.queue, &allowed);
                cx.refresh_windows();
            }
        }
        self.mark_front();
        cx.notify();
    }
}

#[cfg(test)]
#[path = "send_question_queue_tests.rs"]
mod tests;
