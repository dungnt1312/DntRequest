//! Where a tab dragged over the content of a panel would go: near an edge into a new panel on that side, else into this
//! panel. The place is tinted while the tab is over it. The strip of tabs takes a tab by itself (`tab_strip`).

use crate::app_root::AppRoot;
use crate::app_root_panel_split_and_close::NewPlace;
use crate::app_root_tab_moves::TabDestination;
use crate::design_tokens::{TAB_BAR_H, tokens};
use crate::workbench::TabDrag;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::SplitAxis;

/// This share of the width or height, on each side, counts as the edge.
const EDGE: f32 = 0.25;
const TINT: f32 = 0.22;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum DropArea {
    Middle,
    /// `before`: the left or the upper one.
    Edge { axis: SplitAxis, before: bool },
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct DropHover {
    panel: EditorPanelId,
    area: DropArea,
    /// Letting go here does something.
    open: bool,
}

/// Of a point in an area of `size`. `can_split`: whether there is room for one more (beside, below).
fn area_of((x, y): (f32, f32), (width, height): (f32, f32), can_split: (bool, bool)) -> DropArea {
    let edge = |axis, before| DropArea::Edge { axis, before };
    let row = [(x, width, edge(SplitAxis::Row, true)), (width - x, width, edge(SplitAxis::Row, false))];
    let column = [(y, height, edge(SplitAxis::Column, true)), (height - y, height, edge(SplitAxis::Column, false))];
    let offered = row.into_iter().filter(|_| can_split.0).chain(column.into_iter().filter(|_| can_split.1));
    let near = offered.filter(|(distance, length, _)| *distance < length * EDGE).min_by(|a, b| a.0.total_cmp(&b.0));
    near.map_or(DropArea::Middle, |(.., area)| area)
}

impl AppRoot {
    fn drag_over_panel(&mut self, id: EditorPanelId, event: &DragMoveEvent<TabDrag>, cx: &mut Context<Self>) {
        let hover = event.bounds.contains(&event.event.position).then(|| {
            let (at, size) = (event.event.position - event.bounds.origin, event.bounds.size);
            let drag = event.drag(cx);
            // A single tab at the edge of its own panel stays there, so nothing leaves.
            let leaving = self.leaves_with_its_tab(drag.panel, cx).filter(|leaving| *leaving != id);
            let can_split = (self.can_split(id, SplitAxis::Row, leaving), self.can_split(id, SplitAxis::Column, leaving));
            let area = area_of((at.x.into(), at.y.into()), (size.width.into(), size.height.into()), can_split);
            let comes_in = drag.panel != id && self.panels.get(id).is_some_and(|panel| panel.workbench.read(cx).project_key() == drag.project);
            DropHover { panel: id, area, open: area != DropArea::Middle || comes_in }
        });
        // Every panel hears of every move; one that is not under the pointer only takes back its own mark.
        if hover.is_some() || self.panels.drop.is_some_and(|drop| drop.panel == id) {
            self.panels.drop = hover;
        }
    }

    fn drop_on_panel(&mut self, id: EditorPanelId, drag: &TabDrag, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drop) = self.panels.drop.take().filter(|drop| drop.panel == id) else { return };
        let to = match drop.area {
            DropArea::Middle => TabDestination::Panel { id, index: usize::MAX },
            DropArea::Edge { axis, before } => TabDestination::New(NewPlace { beside: id, axis, before }),
        };
        self.move_tab(drag.panel, drag.id, to, window, cx);
    }

    /// Lies over the content of panel `id` while something is dragged, and lets everything through but tabs.
    pub(crate) fn render_drop_layer(&self, id: EditorPanelId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !cx.has_active_drag() {
            return None;
        }
        let tint = self.panels.drop.filter(|drop| drop.panel == id && drop.open).map(|drop| {
            let place = div().absolute().bg(tokens(cx).fb_blue.opacity(TINT));
            let half = relative(0.5);
            match drop.area {
                DropArea::Middle => place.inset_0(),
                DropArea::Edge { axis: SplitAxis::Row, before: true } => place.top_0().bottom_0().left_0().w(half),
                DropArea::Edge { axis: SplitAxis::Row, before: false } => place.top_0().bottom_0().right_0().w(half),
                DropArea::Edge { axis: SplitAxis::Column, before: true } => place.left_0().right_0().top_0().h(half),
                DropArea::Edge { axis: SplitAxis::Column, before: false } => place.left_0().right_0().bottom_0().h(half),
            }
        });
        let layer = div()
            .id(("panel-drop-layer", id.0 as usize))
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .top(px(TAB_BAR_H))
            .on_drag_move(cx.listener(move |root, event: &DragMoveEvent<TabDrag>, _, cx| root.drag_over_panel(id, event, cx)))
            .on_drop(cx.listener(move |root, drag: &TabDrag, window, cx| root.drop_on_panel(id, drag, window, cx)))
            .children(tint);
        Some(layer)
    }
}

#[cfg(test)]
mod tests {
    use super::{DropArea, area_of};
    use req_core::editor_panel_layout::SplitAxis;

    const SIZE: (f32, f32) = (1000., 600.);
    const LEFT: DropArea = DropArea::Edge { axis: SplitAxis::Row, before: true };
    const RIGHT: DropArea = DropArea::Edge { axis: SplitAxis::Row, before: false };
    const TOP: DropArea = DropArea::Edge { axis: SplitAxis::Column, before: true };
    const BOTTOM: DropArea = DropArea::Edge { axis: SplitAxis::Column, before: false };

    fn area(x: f32, y: f32) -> DropArea {
        area_of((x, y), SIZE, (true, true))
    }

    #[test]
    fn the_outer_quarters_are_edges() {
        assert_eq!([area(249., 300.), area(751., 300.), area(500., 149.), area(500., 451.)], [LEFT, RIGHT, TOP, BOTTOM]);
        assert_eq!([area(500., 300.), area(251., 151.), area(749., 449.)], [DropArea::Middle; 3]);
    }

    #[test]
    fn in_a_corner_the_nearer_edge_wins() {
        assert_eq!([area(20., 30.), area(30., 20.), area(990., 570.), area(960., 590.)], [LEFT, TOP, RIGHT, BOTTOM]);
    }

    #[test]
    fn without_room_for_another_panel_only_the_middle_is_left() {
        for point in [(1., 300.), (999., 300.), (500., 1.), (500., 599.), (1., 1.)] {
            assert_eq!(area_of(point, SIZE, (false, false)), DropArea::Middle);
        }
        // Room in one direction only: the corner belongs to that one.
        assert_eq!([area_of((5., 1.), SIZE, (true, false)), area_of((1., 5.), SIZE, (false, true))], [LEFT, TOP]);
        assert_eq!(area_of((500., 1.), SIZE, (true, false)), DropArea::Middle);
    }
}
