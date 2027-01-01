//! One hook that waits, with its whole change and the button that approves it: in the Hooks section of what has it and in
//! the Approvals inbox. The yes is to exactly the text in the box. The button is dead until a moment after that text was on
//! screen to its end: when the text changed under a click, the second click of a double one must not approve the new text.
//! It takes the pointer only: by keyboard hooks are approved in "Review all", where `QuietKeys` guards the keys.

use crate::design_tokens::{icon, space, text_size, tokens};
use crate::send_question_key_guard::PAUSE;
use crate::ui::script_diff_view::{ReadToEnd, ScriptDiffView};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::{segment, segments};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::hook_approvals::HookReason;
use req_core::hook_review::{ShownHook, approve_shown_hook};
use req_core::script_review_text::review_lines;
use req_core::shown_text::one_line;
use req_core::workspace_store::Workspace;

const MAX_NAMES_CHARS: usize = 2_000;

/// What a yes to a script gives away.
pub(crate) const HOOK_POWER: &str = "It can read all variables, secrets included. Text it cuts or changes cannot be masked in its output.";

/// What the yes to the script also allows; a name it makes while it runs is asked for then.
pub(crate) fn written_by_hook(hook: &ShownHook) -> Option<String> {
    let names = hook.writes();
    (!names.is_empty()).then(|| format!("May then write the secret variables: {}", one_line(&names.join(", "), MAX_NAMES_CHARS)))
}

/// The box is out of date: the hook was approved, or is not what was shown any more.
pub(crate) struct HookAnswered;

impl EventEmitter<HookAnswered> for HookReviewBox {}

pub(crate) struct HookReviewBox {
    workspace: Workspace,
    shown: ShownHook,
    text: Entity<ScriptDiffView>,
    /// All of the script instead of what changed in it.
    whole: bool,
    /// Since when the end of this text was on screen long enough; dropped with the text.
    settling: Option<Task<()>>,
    settled: bool,
    busy: bool,
    _sub: Subscription,
}

impl HookReviewBox {
    pub fn new(workspace: Workspace, shown: ShownHook, cx: &mut Context<Self>) -> Self {
        let lines = review_lines(&shown.waiting, false);
        let text = cx.new(|_| ScriptDiffView::new(lines));
        let sub = cx.subscribe(&text, |this, _, _: &ReadToEnd, cx| this.settle(cx));
        Self { workspace, shown, text, whole: false, settling: None, settled: false, busy: false, _sub: sub }
    }

    fn settle(&mut self, cx: &mut Context<Self>) {
        self.settling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |this, cx| {
                this.settled = true;
                cx.notify();
            })
            .ok();
        }));
    }

    pub fn shown(&self) -> &ShownHook {
        &self.shown
    }

    pub fn set_width(&self, width: f32, cx: &mut App) {
        self.text.update(cx, |text, _| text.set_width(width));
    }

    fn show_whole(&mut self, whole: bool, cx: &mut Context<Self>) {
        if self.whole != whole {
            self.whole = whole;
            (self.settling, self.settled) = (None, false);
            let lines = review_lines(&self.shown.waiting, whole);
            self.text.update(cx, |text, cx| text.set_lines(lines, cx));
            cx.notify();
        }
    }

    fn may_approve(&self) -> bool {
        self.settled && !self.busy && !self.shown.is_too_long()
    }

    fn approve(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        if matches!(event, ClickEvent::Keyboard(_)) || !self.may_approve() {
            return;
        }
        self.busy = true;
        let (ws, shown) = (self.workspace.clone(), self.shown.clone());
        let task = cx.background_spawn(async move { approve_shown_hook(&ws, &shown) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => ui_toast::show(Toast::success(format!("Approved: {}", this.shown.title())), cx),
                    Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
                }
                cx.emit(HookAnswered);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for HookReviewBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let removed = self.shown.waiting.reason == HookReason::Removed;
        let ready = self.may_approve();
        let part = |label: &'static str, whole: bool, cx: &mut Context<Self>| segment(label, label, self.whole == whole, cx).on_click(cx.listener(move |this, _, _, cx| this.show_whole(whole, cx)));
        // A new or a removed script is all there is to see.
        let views = matches!(self.shown.waiting.reason, HookReason::Changed | HookReason::SkipChanged).then(|| segments(cx).child(part("Changes", false, cx)).child(part("Whole text", true, cx)));
        let note = match (ready || self.busy, removed) {
            (false, _) if self.shown.is_too_long() => "It never runs like this.",
            (false, _) => "Read to the end first.",
            (true, true) => "Requests will be sent without it.",
            (true, false) => HOOK_POWER,
        };
        let label = if removed { "Accept removal" } else { "Approve" };
        v_flex().w_full().gap(space::MD).children(views.map(|views| h_flex().child(views))).child(self.text.clone()).children(written_by_hook(&self.shown).map(|text| div().text_size(px(text_size::caption())).child(text))).child(
            h_flex()
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(space::MD)
                .child(div().flex_1().min_w(px(200.)).text_size(px(text_size::caption())).text_color(tk.text_secondary).child(note))
                .child(ui_button("hook-approve", ButtonVariant::Primary, ButtonSize::Sm, false, !ready, cx).child(button_icon("check", icon::SM)).child(label).on_click(cx.listener(|this, event: &ClickEvent, _, cx| this.approve(event, cx)))),
        )
    }
}
