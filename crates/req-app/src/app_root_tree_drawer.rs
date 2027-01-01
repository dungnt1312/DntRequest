//! Where the collection tree is: beside the editor, or, in a window without room for both, over it like a drawer
//! until something is opened from it, a press beside it, Esc or Ctrl+B.

use crate::app_root::AppRoot;
use crate::app_root_panel_resize::PanelEdge;
use crate::design_tokens::{control, tokens};
use crate::panel_area_fit::has_room_for_tree;
use gpui_kit::component::v_flex;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum TreePlace {
    Hidden,
    Beside,
    Over,
}

/// What the drawer leaves of the editor at least, to press on.
const LEFT_BESIDE: f32 = control::MD;

impl AppRoot {
    pub(crate) fn width_beside_chat(&self, window: &Window) -> f32 {
        f32::from(window.viewport_size().width) - if self.prefs.chat_open { self.chat_width(window) } else { 0. }
    }

    fn tree_fits(&self, window: &Window) -> bool {
        has_room_for_tree(self.width_beside_chat(window), self.sidebar_width(), self.monitor_open || self.approvals_open)
    }

    /// Asked once per frame. A drawer whose window got wider becomes the usual tree.
    pub(crate) fn place_tree(&mut self, window: &Window) -> TreePlace {
        let fits = self.tree_fits(window);
        self.tree_drawer &= !fits;
        match (self.prefs.sidebar_collapsed, fits) {
            (true, _) => TreePlace::Hidden,
            (_, true) => TreePlace::Beside,
            _ if self.tree_drawer => TreePlace::Over,
            _ => TreePlace::Hidden,
        }
    }

    /// Ctrl+B: hides the tree when it is on screen, else shows it.
    pub(crate) fn toggle_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.close_tree_drawer(cx) {
            return;
        }
        if self.place_tree(window) == TreePlace::Hidden {
            return self.show_sidebar(window, cx);
        }
        self.prefs.sidebar_collapsed = true;
        self.save_prefs();
        cx.notify();
    }

    pub(crate) fn show_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.prefs.sidebar_collapsed {
            self.prefs.sidebar_collapsed = false;
            self.save_prefs();
        }
        self.tree_drawer = !self.tree_fits(window);
        cx.notify();
    }

    /// Whether it was open.
    pub(crate) fn close_tree_drawer(&mut self, cx: &mut Context<Self>) -> bool {
        let open = std::mem::take(&mut self.tree_drawer);
        if open {
            cx.notify();
        }
        open
    }

    pub(crate) fn render_tree(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let tree_panel = self.workbench().read(cx).tree_panel();
        div()
            .relative()
            .flex_none()
            .h_full()
            .w(px(width))
            .child(v_flex().size_full().child(self.render_sidebar_project(cx)).child(div().flex_1().min_h_0().child(tree_panel)))
            .child(Self::panel_resize_handle(PanelEdge::Sidebar, cx))
    }

    /// `room`: the width of the editor column. A layer under the drawer takes the press beside it; menus of the tree lie above both.
    pub(crate) fn render_tree_drawer(&self, room: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tk = tokens(cx);
        let tree = self.render_tree(self.sidebar_width().min(room - LEFT_BESIDE), cx);
        let drawer = div().absolute().top_0().bottom_0().left_0().occlude().bg(tk.surface).border_r_1().border_color(tk.border_strong).shadow_lg().child(tree);
        let layer = div().id("tree-drawer-layer").absolute().inset_0().occlude().on_mouse_down(MouseButton::Left, cx.listener(|root, _, _, cx| {
            root.close_tree_drawer(cx);
        }));
        div().absolute().inset_0().child(layer).child(drawer)
    }
}
