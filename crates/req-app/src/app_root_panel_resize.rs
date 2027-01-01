//! Drag-resizable side panels of the root layout: the collection tree (its right edge; dragged very
//! narrow it hides) and the AI chat panel (its left
//! edge). Widths are remembered in `ui_prefs`; double-clicking a handle restores the default.

use crate::app_root::AppRoot;
use crate::panel_area_fit::EDITOR_MIN;
use gpui_kit::component::resizable::{HandleEdge, resize_handle};
use gpui_kit::*;

pub(crate) const SIDEBAR_DEFAULT_W: f32 = 260.;
const SIDEBAR_MIN_W: f32 = 180.;
const SIDEBAR_MAX_W: f32 = 520.;
/// Releasing the tree edge left of this hides the tree (Ctrl+B shows it again).
const SIDEBAR_COLLAPSE_BELOW: f32 = SIDEBAR_MIN_W / 2.;
pub(crate) const CHAT_DEFAULT_W: f32 = 400.;
const CHAT_MIN_W: f32 = 300.;
/// The chat may take at most this share of the window, and never the least room of the editor.
const CHAT_MAX_SHARE: f32 = 0.7;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PanelEdge {
    Sidebar,
    Chat,
}

/// Drag payload of a panel edge (GPUI tells drags apart by payload type).
#[derive(Clone, Copy)]
pub(crate) struct PanelResize(PanelEdge);

impl Render for PanelResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl AppRoot {
    pub(crate) fn sidebar_width(&self) -> f32 {
        self.prefs.sidebar_width.unwrap_or(SIDEBAR_DEFAULT_W).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W)
    }

    pub(crate) fn chat_width(&self, window: &Window) -> f32 {
        let window_w = f32::from(window.viewport_size().width);
        let max = (window_w * CHAT_MAX_SHARE).min(window_w - EDITOR_MIN).max(CHAT_MIN_W);
        self.prefs.chat_width.unwrap_or(CHAT_DEFAULT_W).clamp(CHAT_MIN_W, max)
    }

    fn drag_panel_edge(&mut self, edge: PanelEdge, x: f32, window: &Window, cx: &mut Context<Self>) {
        match edge {
            PanelEdge::Sidebar => {
                self.prefs.sidebar_collapsed = x < SIDEBAR_COLLAPSE_BELOW;
                if !self.prefs.sidebar_collapsed {
                    self.prefs.sidebar_width = Some(x.clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W));
                }
            }
            PanelEdge::Chat => {
                let width = f32::from(window.viewport_size().width) - x;
                self.prefs.chat_width = Some(width.max(CHAT_MIN_W));
            }
        }
        cx.notify();
    }

    fn reset_panel_edge(&mut self, edge: PanelEdge, cx: &mut Context<Self>) {
        match edge {
            PanelEdge::Sidebar => self.prefs.sidebar_width = None,
            PanelEdge::Chat => self.prefs.chat_width = None,
        }
        self.save_prefs();
        cx.notify();
    }

    /// The draggable band on `edge` (put it inside a `relative` container of that panel).
    pub(crate) fn panel_resize_handle(edge: PanelEdge, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, side) = match edge {
            PanelEdge::Sidebar => ("sidebar-resize", HandleEdge::Trailing),
            PanelEdge::Chat => ("chat-resize", HandleEdge::Leading),
        };
        resize_handle::<PanelResize, PanelResize>(id, Axis::Horizontal)
            .inside(side)
            .on_drag(PanelResize(edge), |drag, _, _, cx| cx.new(|_| *drag))
            // The band occludes the root, so a release over it is saved here.
            .on_drop(cx.listener(|root, _: &PanelResize, _, _| root.save_prefs()))
            .on_click(cx.listener(move |root, event: &ClickEvent, _, cx| {
                if event.click_count() >= 2 {
                    root.reset_panel_edge(edge, cx);
                }
            }))
    }

    /// Follows panel-edge drags anywhere over the root; the width is saved when the drag ends.
    pub(crate) fn on_panel_resize(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_drag_move(cx.listener(|root, event: &DragMoveEvent<PanelResize>, window, cx| {
            let edge = event.drag(cx).0;
            root.drag_panel_edge(edge, f32::from(event.event.position.x), window, cx);
        }))
        .on_drop(cx.listener(|root, _: &PanelResize, _, _| root.save_prefs()))
    }
}
