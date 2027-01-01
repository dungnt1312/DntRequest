//! Drag-and-drop in the tree: move and reorder. A line between rows shows where the item goes, a
//! highlighted folder that it goes inside (rules in `tree_drop_rules`).

use super::tree_drop_rules::{DropTarget, Zone, resolve_drop, zone_at};
use super::tree_filter::ambiguous_folder;
use super::{TreeEvent, TreePanel};
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::hook_item_moves::move_by_user;
use req_core::item_path::ItemPath;

/// The dragged item; it also draws itself under the pointer.
#[derive(Clone)]
pub(super) struct TreeDrag {
    pub path: ItemPath,
    pub is_folder: bool,
}

impl Render for TreeDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        div()
            .px(space::MD)
            .py(space::XS)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.accent_text)
            .bg(tk.surface_raised)
            .text_size(px(text_size::body()))
            .text_color(tk.text)
            .child(self.path.name().to_string())
    }
}

impl TreePanel {
    fn hover_drop(&mut self, target: DropTarget, drag: &TreeDrag, cx: &mut Context<Self>) {
        // A filtered tree does not show the real order: nothing can be dropped then.
        let allowed = self.filter.read(cx).value().trim().is_empty() && resolve_drop(&self.tree, &drag.path, drag.is_folder, &target).is_some();
        let target = allowed.then_some(target);
        if self.drop_target != target {
            self.drop_target = target;
            cx.notify();
        }
    }

    pub(super) fn drag_over_row(&mut self, path: &ItemPath, is_folder: bool, expanded: bool, event: &DragMoveEvent<TreeDrag>, cx: &mut Context<Self>) {
        // Every row gets the move; only the one under the pointer answers.
        if !event.bounds.contains(&event.event.position) {
            return;
        }
        let y = (event.event.position.y - event.bounds.origin.y) / event.bounds.size.height;
        let drag = event.drag(cx).clone();
        self.hover_drop(DropTarget { item: Some((path.clone(), is_folder)), zone: zone_at(y, is_folder, expanded) }, &drag, cx);
    }

    /// The space below the last row.
    pub(super) fn root_area(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let marked = cx.has_active_drag() && self.drop_target.as_ref().is_some_and(|t| t.item.is_none());
        div()
            .id("tree-root-area")
            .flex_1()
            .min_h(px(40.))
            .border_t_2()
            .border_color(if marked { tk.fb_blue } else { transparent_black() })
            .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, window, cx| this.open_root_menu(event.position, window, cx)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<TreeDrag>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    let drag = event.drag(cx).clone();
                    this.hover_drop(DropTarget { item: None, zone: Zone::After }, &drag, cx);
                }
            }))
            .on_drop(cx.listener(|this, drag: &TreeDrag, _, cx| this.finish_drop(drag, cx)))
    }

    pub(super) fn finish_drop(&mut self, drag: &TreeDrag, cx: &mut Context<Self>) {
        cx.notify();
        let Some(target) = self.drop_target.take() else { return };
        let Some((parent, index)) = resolve_drop(&self.tree, &drag.path, drag.is_folder, &target) else { return };
        let Some(ws) = self.workspace.clone() else { return };
        let (from, is_folder) = (drag.path.clone(), drag.is_folder);
        if let Some(problem) = ambiguous_folder(&ws, &from, is_folder) {
            return ui_toast::show(Toast::error(problem), cx);
        }
        match move_by_user(&ws, &from, parent.as_ref(), index) {
            Ok(to) => {
                if is_folder && to != from {
                    self.move_fold_state(&from, &to);
                }
                self.select(to.clone(), is_folder, cx);
                cx.emit(TreeEvent::ExpandChanged);
                if to != from {
                    cx.emit(TreeEvent::Moved { from, to, is_folder });
                }
            }
            Err(err) => ui_toast::show(Toast::error(format!("Couldn't move: {err:#}")), cx),
        }
        self.reload(cx);
    }
}
