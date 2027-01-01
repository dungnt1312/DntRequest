//! The two scripts, one at a time, with what can be done to them in the row above.

use super::HookPane;
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::{segment, segments, tip};
use gpui_kit::component::input::{Editor, EditorState, Escape, InputEvent};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Side, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::hook_approvals::show_output_to_agents;
use req_core::hook_review::slot_title;
use req_core::request_hooks::{HookPlace, HookSlot};

const EDITOR_H: f32 = 300.;
const SHOW_TO_AGENTS: &str = "Show output to agents";
const SHOW_TO_AGENTS_RISK: &str = "Secrets in it are masked, but a hook can turn a secret into another form, which the mask does not recognise. Off again when the script changes.";

impl HookPane {
    pub(super) fn editor(text: &str, window: &mut Window, cx: &mut Context<Self>) -> (Entity<EditorState>, Subscription) {
        let text = text.to_string();
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).language("javascript").line_number(true).soft_wrap(true);
            state.set_value(text, window, cx);
            state
        });
        let sub = cx.subscribe(&editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.edited(cx);
            }
        });
        (editor, sub)
    }

    /// The user's click on the switch below the approved script in `slot`.
    fn set_shown_to_agents(&mut self, slot: HookSlot, on: bool, cx: &mut Context<Self>) {
        let (Some(ws), Some(item)) = (self.workspace.clone(), self.item.clone()) else { return };
        let Some(text) = self.known.as_ref().map(|known| known.in_file().text(slot)) else { return };
        let place = if self.is_request { HookPlace::request(&item, slot) } else { HookPlace::folder(&item, slot) };
        if let Err(err) = show_output_to_agents(&ws, item.collection(), &place, &text, on) {
            ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        self.refresh(Some(item), cx);
    }

    /// Only for the script as it is saved and approved: the switch belongs to exactly that text. With its position.
    fn agent_switch(&self, slot: HookSlot, cx: &mut Context<Self>) -> Option<(Switch, bool)> {
        let known = self.known.as_ref()?;
        let on = known.shows_to_agents(slot).filter(|_| self.now(cx).text(slot) == known.in_file().text(slot))?;
        let name = if slot == HookSlot::After { "hook-agents-after" } else { "hook-agents-before" };
        let switch = Switch::new(name).label(SHOW_TO_AGENTS).label_side(Side::Left).checked(on).tooltip(SHOW_TO_AGENTS_RISK);
        Some((switch.on_click(cx.listener(move |this, on: &bool, _, cx| this.set_shown_to_agents(slot, *on, cx))), on))
    }

    fn render_save_button(&self, unsaved: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        ui_button("hooks-save", ButtonVariant::Secondary, ButtonSize::Md, false, !unsaved, cx)
            .child(button_icon("check", icon::MD))
            .child("Save hooks")
            .tooltip(tip("They run for every request below, so they are saved only with this button"))
            .when(unsaved, |button| button.on_click(cx.listener(|this, _, _, cx| this.save_folder(cx))))
    }

    /// Which script, what agents see of it, and for a folder the button that saves both; the script below.
    pub(super) fn render_editor(&self, cx: &mut Context<Self>) -> Div {
        let slot = self.shown;
        let part = |id: &'static str, of: HookSlot, cx: &mut Context<Self>| {
            segment(id, slot_title(of), of == slot, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.shown = of;
                cx.notify();
            }))
        };
        let choice = segments(cx).child(part("hook-before", HookSlot::Before, cx)).child(part("hook-after", HookSlot::After, cx));
        let unsaved = self.is_unsaved(cx);
        let (switch, shows) = self.agent_switch(slot, cx).unzip();
        let save = (!self.is_request).then(|| self.render_save_button(unsaved, cx));
        let bar = h_flex().flex_wrap().items_center().gap(space::LG).min_h(px(control::MD)).child(choice).child(div().flex_1()).children(switch).children(save);
        let warning = tokens(cx).warning;
        let note = |text: &'static str| div().text_size(px(text_size::caption())).text_color(warning).child(text);
        // Tab indents in it, so Escape is the way out for the keyboard; the editor itself would keep the key.
        let leave = cx.listener(|this, _: &Escape, window, cx| {
            window.focus(&this.focus, cx);
            cx.stop_propagation();
        });
        let editor = if slot == HookSlot::After { &self.after } else { &self.before };
        let frame = div().w_full().h(px(EDITOR_H)).rounded(px(radius::MD)).border_1().border_color(tokens(cx).border).overflow_hidden().capture_action(leave);
        v_flex()
            .w_full()
            .gap(space::MD)
            .child(bar)
            .children((shows == Some(true)).then(|| note(SHOW_TO_AGENTS_RISK)))
            .children(unsaved.then(|| note("Not saved yet: requests still run the saved scripts.")))
            .child(frame.child(Editor::new(editor).h_full().appearance(false)))
    }
}
