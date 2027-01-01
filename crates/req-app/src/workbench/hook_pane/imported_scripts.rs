//! Under the editors: scripts that came with an import. They are there to be read and rewritten; nothing runs them, so there
//! is nothing to approve. The user can copy one, and delete it like any other text here: it is gone once the item is saved.

use super::HookPane;
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::script_diff_view::ScriptDiffView;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::hook_review::slot_title;
use req_core::request_hooks::{HookSlot, ImportedScripts};
use req_core::script_review_text::plain_lines;

pub(super) struct ImportedView {
    slot: HookSlot,
    text: String,
    view: Entity<ScriptDiffView>,
}

impl ImportedView {
    pub fn set_width(&self, width: f32, cx: &mut App) {
        self.view.update(cx, |view, _| view.set_width(width));
    }
}

impl HookPane {
    pub(super) fn views_of(scripts: &ImportedScripts, cx: &mut Context<Self>) -> Vec<ImportedView> {
        let view = |slot: HookSlot, text: &String, cx: &mut Context<Self>| ImportedView { slot, text: text.clone(), view: cx.new(|_| ScriptDiffView::new(plain_lines(text))) };
        [(HookSlot::Before, &scripts.before), (HookSlot::After, &scripts.after)].into_iter().filter(|(_, text)| !text.is_empty()).map(|(slot, text)| view(slot, text, cx)).collect()
    }

    pub(super) fn imported_texts(&self) -> ImportedScripts {
        let text = |slot| self.imported.iter().find(|imported| imported.slot == slot).map(|imported| imported.text.clone()).unwrap_or_default();
        ImportedScripts { before: text(HookSlot::Before), after: text(HookSlot::After) }
    }

    fn delete_imported(&mut self, slot: HookSlot, cx: &mut Context<Self>) {
        self.imported.retain(|imported| imported.slot != slot);
        self.edited(cx);
    }

    fn render_imported_script(&self, index: usize, imported: &ImportedView, cx: &mut Context<Self>) -> Div {
        let (slot, text) = (imported.slot, imported.text.clone());
        let button = |id: &'static str, icon_name: &'static str, label: &'static str, cx: &mut Context<Self>| ui_button((id, index), ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).child(button_icon(icon_name, icon::SM)).child(label);
        let title = h_flex()
            .flex_wrap()
            .items_center()
            .gap(space::MD)
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child("Imported script, not run"))
            .child(div().flex_1().min_w(px(120.)).truncate().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(format!("{} in the program it comes from", slot_title(slot))))
            .child(button("hook-imported-copy", "copy", "Copy", cx).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))))
            .child(button("hook-imported-delete", "trash", "Delete", cx).on_click(cx.listener(move |this, _, _, cx| this.delete_imported(slot, cx))));
        v_flex().w_full().gap(space::SM).child(title).child(imported.view.clone())
    }

    pub(super) fn render_imported(&self, cx: &mut Context<Self>) -> Vec<Div> {
        self.imported.iter().enumerate().map(|(index, imported)| self.render_imported_script(index, imported, cx)).collect()
    }
}
