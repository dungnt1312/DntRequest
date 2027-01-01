//! Hooks in the Approvals view: the script of a row in the list, and the scripts of "Review all", where a row takes a
//! tick only after its script was on screen to the end.

use super::ApprovalsView;
use super::batch_review::OpenReview;
use crate::design_tokens::{icon, space};
use crate::hook_review_box::{HookAnswered, HookReviewBox};
use crate::ui::script_diff_view::{ReadToEnd, ScriptDiffView};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::SCROLL_GUTTER;
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::hook_review::ShownHook;
use req_core::project_ref::ProjectKey;
use req_core::script_review_text::review_lines;
use req_core::workspace_store::Workspace;
use std::time::Instant;

/// Padding, lines and tick beside a script, at the most.
const BESIDE_W: f32 = 70.;

/// The script open in "Review all".
pub(super) struct OpenScript {
    pub row: usize,
    pub text: Entity<ScriptDiffView>,
    _sub: Subscription,
}

impl ApprovalsView {
    /// Before drawing: the scripts break their lines to the room there is.
    pub(super) fn fit_scripts(&self, cx: &mut App) {
        let width = self.width - 2. * f32::from(space::LG) - SCROLL_GUTTER - BESIDE_W;
        if let Some((_, open, _)) = &self.opened_hook {
            open.update(cx, |open, cx| open.set_width(width, cx));
        }
        if let Some(OpenReview::List { script: Some(script), .. }) = &self.review {
            script.text.update(cx, |text, _| text.set_width(width));
        }
    }

    /// The open box of a row, as long as the row is still about the same text.
    pub(super) fn shown_hook(&self, project: &ProjectKey, hook: &ShownHook, cx: &App) -> Option<Entity<HookReviewBox>> {
        self.opened_hook.as_ref().filter(|(key, open, _)| key == project && open.read(cx).shown() == hook).map(|(_, open, _)| open.clone())
    }

    pub(super) fn open_hook(&mut self, project: ProjectKey, ws: Workspace, hook: Option<ShownHook>, cx: &mut Context<Self>) {
        self.opened_hook = hook.map(|hook| {
            let open = cx.new(|cx| HookReviewBox::new(ws.clone(), hook, cx));
            // Refused or stored: the list has something else to show.
            let sub = cx.subscribe(&open, move |this, _, _: &HookAnswered, cx| this.read(&ws, cx));
            (project, open, sub)
        });
        cx.notify();
    }

    /// Opens the script of a row of "Review all", or closes it.
    fn toggle_script(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(OpenReview::List { review, script, .. }) = &mut self.review else { return };
        if script.as_ref().is_some_and(|open| open.row == row) {
            *script = None;
        } else if let Some(hook) = review.rows().get(row).and_then(|row| row.hook()) {
            let lines = review_lines(&hook.waiting, false);
            let text = cx.new(|_| ScriptDiffView::new(lines));
            let sub = cx.subscribe(&text, move |this, _, _: &ReadToEnd, cx| {
                if let Some(OpenReview::List { review, .. }) = &mut this.review {
                    review.note_read(row);
                    cx.notify();
                }
            });
            *script = Some(OpenScript { row, text, _sub: sub });
        }
        cx.notify();
    }

    /// Space on a row whose script was not read yet: opens it, then goes on page by page. False when the row can be ticked.
    pub(super) fn read_on(&mut self, row: usize, now: Instant, cx: &mut Context<Self>) -> bool {
        let Some(OpenReview::List { review, script, keys, .. }) = &mut self.review else { return false };
        if review.rows().get(row).is_none_or(|row| row.hook().is_none()) {
            return false;
        }
        if review.may_tick(row) {
            // Space held down to page through a script is no tick at its end.
            return !keys.tick_counts(now);
        }
        keys.note_page(now);
        match script.as_ref().filter(|open| open.row == row) {
            Some(open) => open.text.update(cx, |text, cx| text.page(cx)),
            None => self.toggle_script(row, cx),
        }
        true
    }

    pub(super) fn render_script_button(&self, row: usize, open: bool, cx: &mut Context<Self>) -> Div {
        let (icon, label) = if open { ("chevron-up", "Hide script") } else { ("chevron-down", "Show script") };
        h_flex().child(ui_button(("review-script", row), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon(icon, icon::SM)).child(label).on_click(cx.listener(move |this, _, _, cx| this.toggle_script(row, cx))))
    }
}
