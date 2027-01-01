//! Inline rename in the tree: Enter commits, Esc (or leaving the input) cancels, a refused name is
//! explained under the input.

use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::{ui_field_refused, ui_text_field};
use super::tree_filter::ambiguous_folder;
use super::{TreeEvent, TreePanel};
use crate::design_tokens::{space, text_size, tokens};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::hook_item_moves::rename_by_user;
use req_core::item_path::ItemPath;

pub(super) struct Rename {
    path: ItemPath,
    is_folder: bool,
    input: Entity<InputState>,
    error: Option<SharedString>,
    _sub: Subscription,
}

impl Rename {
    pub(super) fn is_for(&self, path: &ItemPath, is_folder: bool) -> bool {
        self.path == *path && self.is_folder == is_folder
    }
}

impl TreePanel {
    pub(super) fn start_rename(&mut self, path: ItemPath, is_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = path.name().to_string();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(name, window, cx);
            state
        });
        let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            // Events of an input already replaced or closed are ignored.
            if this.rename.as_ref().is_none_or(|r| r.input != *input) {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => this.commit_rename(window, cx),
                InputEvent::Blur => {
                    this.rename = None;
                    cx.notify();
                }
                InputEvent::Change => {
                    if let Some(rename) = &mut this.rename {
                        rename.error = None;
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.selected = Some((path.clone(), is_folder));
        self.rename = Some(Rename { path, is_folder, input, error: None, _sub: sub });
        cx.notify();
    }

    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn renamed_path(&self, path: &ItemPath, is_folder: bool, typed: &str) -> anyhow::Result<ItemPath> {
        let ws = self.workspace.as_ref().ok_or_else(|| anyhow::anyhow!("the workspace folder isn't open"))?;
        anyhow::ensure!(!typed.contains(['/', '\\']), "a name can't contain / or \\");
        let to = match path.parent() {
            Some(parent) => parent.join(typed)?,
            None => ItemPath::parse(typed)?,
        };
        if to != *path {
            if let Some(problem) = ambiguous_folder(ws, path, is_folder) {
                anyhow::bail!(problem);
            }
            rename_by_user(ws, path, &to)?;
        }
        Ok(to)
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = &self.rename else { return };
        let (from, is_folder, typed) = (rename.path.clone(), rename.is_folder, rename.input.read(cx).value().trim().to_string());
        match self.renamed_path(&from, is_folder, &typed) {
            Err(err) => {
                if let Some(rename) = &mut self.rename {
                    rename.error = Some(format!("{err:#}").into());
                }
                cx.notify();
            }
            Ok(to) => {
                self.cancel_rename(window, cx);
                if to == from {
                    return;
                }
                if is_folder {
                    self.move_fold_state(&from, &to);
                    cx.emit(TreeEvent::ExpandChanged);
                }
                self.selected = Some((to.clone(), is_folder));
                cx.emit(TreeEvent::Renamed { from, to, is_folder });
                self.reload(cx);
            }
        }
    }

    pub(super) fn render_rename(&self, rename: &Rename, cx: &App) -> AnyElement {
        let tk = tokens(cx);
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(space::XXS)
            .child(ui_field_refused(ui_text_field(Input::new(&rename.input), ButtonSize::Sm, cx).px(space::XS), rename.error.is_some(), cx))
            .children(rename.error.clone().map(|e| div().text_size(px(text_size::micro())).text_color(tk.danger).child(e)))
            .into_any_element()
    }
}
