//! "New folder" and "New collection" of the save dialog: a name typed in the tree, where the folder will be.

use super::super::tree_panel::row_indent;
use super::SaveRequestDialog;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::save_destination::create_folder_in;

pub(super) struct NewFolder {
    /// `None` = a new collection.
    pub parent: Option<ItemPath>,
    input: Entity<InputState>,
    error: Option<SharedString>,
    _sub: Subscription,
}

impl SaveRequestDialog {
    pub(super) fn start_new_folder(&mut self, parent: Option<ItemPath>, window: &mut Window, cx: &mut Context<Self>) {
        let hint = if parent.is_some() { "Folder name" } else { "Collection name" };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            // Events of an input already replaced or closed are ignored.
            let Some(new) = this.new_folder.as_mut().filter(|new| new.input == *input) else { return };
            match event {
                InputEvent::PressEnter { .. } => drop(this.commit_new_folder(window, cx)),
                InputEvent::Change => {
                    new.error = None;
                    cx.notify();
                }
                _ => {}
            }
        });
        // The filter could hide the row the new one belongs to.
        self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        if let Some(parent) = &parent {
            self.choice.unfold(parent);
        }
        input.update(cx, |input, cx| input.focus(window, cx));
        self.new_folder = Some(NewFolder { parent, input, error: None, _sub: sub });
        self.scroll_to_new_folder(cx);
        self.error = None;
        cx.notify();
    }

    /// Its row stands below the folder it goes into, or above all others for a new collection.
    fn scroll_to_new_folder(&self, cx: &App) {
        let Some(new) = &self.new_folder else { return };
        let below = |parent: &ItemPath| self.choice.rows(&self.filter_text(cx)).iter().position(|row| row.path == *parent).map(|at| at + 1);
        self.scroll.scroll_to_item(new.parent.as_ref().and_then(below).unwrap_or(0));
    }

    pub(super) fn cancel_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_folder = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Makes the folder and chooses it. False = the name was refused, which is said under the input.
    pub(super) fn commit_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(new) = &mut self.new_folder else { return true };
        match create_folder_in(&self.workspace, new.parent.as_ref(), &new.input.read(cx).value()) {
            Ok(path) => {
                self.choice.selected = Some(path);
                self.cancel_new_folder(window, cx);
                self.reload(window, cx);
                true
            }
            Err(err) => {
                new.error = Some(format!("{err:#}").into());
                // The row is higher now.
                self.scroll_to_new_folder(cx);
                cx.notify();
                false
            }
        }
    }

    pub(super) fn render_new_folder(&self, new: &NewFolder, depth: usize, cx: &App) -> AnyElement {
        let tk = tokens(cx);
        v_flex()
            .flex_none()
            .pl(row_indent(depth))
            .pr(space::XS)
            // Scrolled to the edge of the list, the border of the field must not touch it.
            .py(space::XS)
            .gap(space::XXS)
            .child(ui_field_refused(ui_text_field(Input::new(&new.input), ButtonSize::Sm, cx), new.error.is_some(), cx))
            .children(new.error.clone().map(|error| div().text_size(px(text_size::caption())).text_color(tk.danger).child(error)))
            .into_any_element()
    }
}
