//! Drawing the save dialog. Its rows are the sidebar's (`tree_row_frame`), and so are its keys: the dialog has the
//! key context of the tree.

use super::super::tree_panel::{NavKey, Row, fold_arrow, folder_icon, tree_row_frame};
use super::{SaveDialogEvent, SaveKind, SaveRequestDialog};
use crate::app_commands::{CancelTree, FilterDown, Fold, OpenItem, SelectDown, SelectUp, TREE_CONTEXT, TREE_FILTER_CONTEXT, Unfold};
use crate::design_tokens::{ROW_H, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_modal::modal_title;
use crate::ui::ui_text_field::{ui_field_refused, ui_search_field, ui_text_field};
use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Rows of the folder list on screen; the rest scrolls.
const LIST_ROWS: f32 = 8.;

impl SaveRequestDialog {
    fn render_folder(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.choice.selected.as_ref() == Some(&row.path);
        let (path, folded) = (row.path.clone(), row.path.clone());
        let arrow = div()
            .id(SharedString::from(format!("save-to-fold-{path}")))
            .child(fold_arrow(row.expanded, cx))
            // Nothing to unfold; the space stays, so that names line up.
            .when(!self.choice.has_folders(&path), |d| d.invisible())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.choice.toggle(&folded);
                cx.notify();
            }));
        tree_row_frame(SharedString::from(format!("save-to-{path}")), row.depth, chosen.then_some(tokens(cx).selected), cx)
            .child(arrow)
            .child(folder_icon(row.expanded && self.choice.has_folders(&row.path), self.colors.of(&row.path), cx))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(path.name().to_string()))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() > 1 {
                    this.choice.toggle(&path);
                }
                this.choose(&path, window, cx);
            }))
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let hint = |text: SharedString, color: Hsla| div().p(space::MD).text_size(px(text_size::caption())).text_color(color).child(text).into_any_element();
        let mut items: Vec<AnyElement> = Vec::new();
        let rows = self.choice.rows(&self.filter_text(cx));
        for row in &rows {
            items.push(self.render_folder(row, cx));
            if let Some(new) = self.new_folder.as_ref().filter(|new| new.parent.as_ref() == Some(&row.path)) {
                items.push(self.render_new_folder(new, row.depth + 1, cx));
            }
        }
        if let Some(new) = self.new_folder.as_ref().filter(|new| new.parent.is_none()) {
            items.insert(0, self.render_new_folder(new, 0, cx));
        } else if let Some(error) = &self.tree_error {
            items = vec![hint(error.clone(), tk.danger)];
        } else if !self.choice.loaded {
            items.push(hint("Loading…".into(), tk.text_secondary));
        } else if self.choice.is_empty() {
            items.push(self.render_empty(cx));
        } else if rows.is_empty() {
            items.push(hint("No folder matches the filter.".into(), tk.text_secondary));
        }
        v_flex()
            .id("save-to-folders")
            .track_scroll(&self.scroll)
            .h(px(ROW_H * LIST_ROWS))
            .flex_none()
            .overflow_y_scroll()
            .p(space::XS)
            .gap(space::XXS)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .children(items)
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(space::MD)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("No collections yet"))
            .child(div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child("A request is saved in a collection. Create the first one here."))
            .child(self.new_folder_button("save-to-first-collection", "New collection", true, cx))
            .into_any_element()
    }

    fn new_folder_button(&self, id: &'static str, label: &'static str, collection: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        ui_button(id, ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon(if collection { "plus" } else { "folder-plus" }, icon::MD)).child(label).on_click(cx.listener(move |this, _, window, cx| {
            let parent = if collection { None } else { this.choice.selected.clone() };
            this.start_new_folder(parent, window, cx);
        }))
    }
}

impl Render for SaveRequestDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let label = |text: &'static str| div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(text);
        let place = self.choice.selected.as_ref().map(|path| path.parts().collect::<Vec<_>>().join(" / ")).unwrap_or_default();
        let name = v_flex()
            .gap(space::XS)
            .child(label("Name"))
            .child(div().key_context(TREE_FILTER_CONTEXT).child(ui_field_refused(ui_text_field(Input::new(&self.name), ButtonSize::Md, cx), self.error.is_some(), cx)))
            .children(self.error.clone().map(|error| div().text_size(px(text_size::caption())).text_color(tk.danger).child(error)));
        let folders = v_flex()
            .gap(space::XS)
            .child(h_flex().gap(space::SM).child(label("Save to")).child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).font_weight(FontWeight::MEDIUM).child(place)))
            .when(self.choice.is_long(), |d| d.child(div().key_context(TREE_FILTER_CONTEXT).child(ui_search_field(&self.filter, ButtonSize::Md, cx))))
            .child(self.render_list(cx));
        // Without a collection the empty list has the one button that helps.
        let some = !self.choice.is_empty();
        let buttons = h_flex()
            .gap(space::MD)
            .when(some, |d| d.child(self.new_folder_button("save-to-new-folder", "New folder", false, cx)).child(self.new_folder_button("save-to-new-collection", "New collection", true, cx)))
            .child(div().flex_1())
            .child(ui_button("save-to-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(SaveDialogEvent::Cancel))))
            .child(ui_button("save-to-ok", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("Save").on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))));
        v_flex()
            .id("save-request-dialog")
            .track_focus(&self.focus)
            .key_context(TREE_CONTEXT)
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| this.press(NavKey::Up, window, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| this.press(NavKey::Down, window, cx)))
            .on_action(cx.listener(|this, _: &Fold, window, cx| this.press(NavKey::Left, window, cx)))
            .on_action(cx.listener(|this, _: &Unfold, window, cx| this.press(NavKey::Right, window, cx)))
            .on_action(cx.listener(|this, _: &OpenItem, window, cx| this.submit(window, cx)))
            // Down from the name or the filter: into the list, on the chosen folder.
            .on_action(cx.listener(|this, _: &FilterDown, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CancelTree, window, cx| this.cancel(window, cx)))
            .gap(space::LG)
            .child(modal_title(if self.kind == SaveKind::Copy { "Save request as" } else { "Save request" }))
            .child(name)
            .child(folders)
            .child(buttons)
    }
}
