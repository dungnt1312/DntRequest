//! Above the editors: each hook that stops the request until the user has looked at it, with its change on demand.

use super::HookPane;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::hook_review_box::{HookAnswered, HookReviewBox};
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::hook_review::{ShownHook, slot_title};
use req_core::request_hooks::HookSlot;

fn save_first(slots: &[HookSlot]) -> String {
    let names: Vec<&str> = slots.iter().map(|slot| slot_title(*slot)).collect();
    format!("{}: this text was not typed here since it was approved (a restored tab, a copy or a file). Save it first, then review it.", names.join(", "))
}

impl HookPane {
    /// `None` closes the open one.
    pub(super) fn show_review(&mut self, hook: Option<ShownHook>, cx: &mut Context<Self>) {
        self.opened = hook.zip(self.workspace.clone()).map(|(hook, ws)| cx.new(|cx| HookReviewBox::new(ws, hook, cx)));
        self._opened_sub = self.opened.as_ref().map(|opened| cx.subscribe(opened, |this, _, _: &HookAnswered, cx| this.refresh(this.item.clone(), cx)));
        self.set_width(self.width, cx);
        cx.notify();
    }

    /// "Review" from somewhere else: opens the first one.
    pub fn open_first(&mut self, cx: &mut Context<Self>) {
        if self.opened.is_none() {
            self.show_review(self.waiting.first().cloned(), cx);
        }
    }

    pub(super) fn render_notes(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let problem = self.problem.clone().map(|problem| ui_feedback(Tone::Danger, Some("Hooks could not be checked".into()), problem, None, cx));
        let unsaved = (!self.unsaved.is_empty()).then(|| ui_feedback(Tone::Warning, None, save_first(&self.unsaved), None, cx));
        let changed = self.file_changed.then(|| {
            let reload = ui_button("hooks-reload", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("refresh", icon::SM)).child("Reload").on_click(cx.listener(|this, _, window, cx| this.reload(window, cx)));
            ui_feedback(Tone::Warning, None, "The hooks in the file changed while you were typing. Saving writes yours over them; Reload drops yours.", Some(reload.into_any_element()), cx)
        });
        [problem, changed, unsaved].into_iter().flatten().collect()
    }

    fn render_waiting_hook(&self, index: usize, hook: &ShownHook, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let opened = self.opened.as_ref().filter(|opened| opened.read(cx).shown() == hook).cloned();
        let (icon, label) = if opened.is_some() { ("chevron-up", "Hide changes") } else { ("chevron-down", "Show changes") };
        let next = if opened.is_some() { None } else { Some(hook.clone()) };
        let toggle = ui_button(("hook-review", index), ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon(icon, icon::SM)).child(label).on_click(cx.listener(move |this, _, _, cx| this.show_review(next.clone(), cx)));
        let line = h_flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(space::MD)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(220.))
                    .gap(space::XXS)
                    .child(h_flex().flex_wrap().gap(space::MD).items_center().child(ui_badge("Needs review", Tone::Warning, cx)).child(div().min_w_0().font_weight(FontWeight::SEMIBOLD).child(hook.title())))
                    .child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(format!("This hook is waiting for your review. {}", hook.waiting.reason.text()))),
            )
            .child(toggle);
        v_flex().w_full().gap(space::MD).py(space::MD).rounded(px(radius::MD)).child(line).children(opened)
    }

    pub(super) fn render_waiting(&self, cx: &mut Context<Self>) -> Vec<Div> {
        self.waiting.iter().enumerate().map(|(index, hook)| self.render_waiting_hook(index, hook, cx)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::save_first;
    use req_core::request_hooks::HookSlot;

    #[test]
    fn an_unsaved_text_names_its_editor() {
        assert!(save_first(&[HookSlot::Before, HookSlot::Skip]).starts_with("Before request, Skipped hooks: "));
    }
}
