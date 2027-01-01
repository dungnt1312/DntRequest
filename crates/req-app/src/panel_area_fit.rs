//! What has room: all panels or only the focused one, one more panel, and how the bar under the tabs shares its
//! width. Pure arithmetic, asked by `AppRoot` and the views; nothing measures the window by itself.

use crate::design_tokens::{EDITOR_PANEL_MIN_H, EDITOR_PANEL_MIN_W, PICKER_MAX_W, space};
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::{EditorPanelLayout, SplitAxis};

/// The least size of one of several panels. A single one may be smaller.
pub(crate) const PANEL_MIN: (f32, f32) = (EDITOR_PANEL_MIN_W, EDITOR_PANEL_MIN_H);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PanelAreaFit {
    Tree,
    /// Under a row of chips. The layout stays as it is and comes back with the room.
    FocusedOnly,
}

/// The same limit in both directions, so nothing flickers while the window is resized.
pub(crate) fn fit(layout: &EditorPanelLayout, available: (f32, f32)) -> PanelAreaFit {
    let need = layout.min_size(PANEL_MIN);
    let single = matches!(layout, EditorPanelLayout::Panel(_));
    if single || (need.0 <= available.0 && need.1 <= available.1) { PanelAreaFit::Tree } else { PanelAreaFit::FocusedOnly }
}

/// Room for one more panel next to `beside`. `leaving`: a panel that closes at the same time.
pub(crate) fn can_split(layout: &EditorPanelLayout, beside: EditorPanelId, axis: SplitAxis, leaving: Option<EditorPanelId>, available: (f32, f32)) -> bool {
    let mut wanted = layout.clone();
    wanted.split(beside, EditorPanelId(u32::MAX), axis, false);
    if let Some(leaving) = leaving {
        wanted.remove(leaving);
    }
    fit(&wanted, available) == PanelAreaFit::Tree
}

/// Monitor and Approvals need this much beside the collection tree, the editor less: its environment and PROD badge
/// have to stay in sight.
const OTHER_VIEW_MIN: f32 = 440.;
pub(crate) const EDITOR_MIN: f32 = 280.;

/// Whether an open collection tree is drawn. `without`: the width between the window's edge and the chat. The tree
/// gives way only to a window too small for anything beside it, never to panels; there it opens over the editor
/// (`app_root_tree_drawer`).
pub(crate) fn has_room_for_tree(without: f32, tree_w: f32, other_view: bool) -> bool {
    without - tree_w >= if other_view { OTHER_VIEW_MIN } else { EDITOR_MIN }
}

/// Least widths in the bar at font scale 1: an icon and an arrow with a few letters between them, and "PROD".
const ENVIRONMENT_MIN: f32 = 104.;
const PROJECT_MIN: f32 = 60.;
const PROD_BADGE: f32 = 52.;
/// Less of a breadcrumb than this says nothing.
const BREADCRUMB_MIN: f32 = 60.;

/// A chip of a panel at its narrowest, at font scale 1: its number, and "PROD".
const CHIP_MIN: f32 = 30.;

/// Names give way to it, so that no PROD badge is scrolled out of sight.
pub(crate) fn chip_min_width(production: bool, font_scale: f32) -> f32 {
    (CHIP_MIN + if production { PROD_BADGE } else { 0. }) * font_scale
}

/// How wide a name in the row of chips may get when `room` is there for all of them: only the long ones are cut off.
pub(crate) fn longest_name(mut widths: Vec<f32>, room: f32) -> f32 {
    widths.sort_by(f32::total_cmp);
    let (mut left, count) = (room, widths.len());
    for (index, width) in widths.into_iter().enumerate() {
        let share = left / (count - index) as f32;
        if width > share {
            return share.max(0.);
        }
        left -= width;
    }
    f32::INFINITY
}

/// The widest each part of the context bar may get. The environment comes first: nobody may send without seeing it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ContextBarFit {
    pub project_w: f32,
    pub breadcrumb: bool,
    /// With the PROD badge.
    pub environment_w: f32,
}

impl ContextBarFit {
    /// `width`: of the panel.
    pub(crate) fn new(width: f32, production: bool, font_scale: f32) -> Self {
        let badge = if production { PROD_BADGE * font_scale } else { 0. };
        let usable = (width - 2. * f32::from(space::MD) - f32::from(space::MD)).max(0.);
        let least = ENVIRONMENT_MIN * font_scale + badge;
        let widest = PICKER_MAX_W * font_scale + badge;
        // The longer of the two names may be the environment's: it gets the larger half, and all of it before anything else.
        let environment_w = (usable * 0.55).clamp(least, widest).min(usable.max(least));
        let project_w = (usable - environment_w).clamp(0., PICKER_MAX_W * font_scale);
        let breadcrumb = usable >= least + PROJECT_MIN * font_scale + BREADCRUMB_MIN * font_scale;
        Self { project_w, breadcrumb, environment_w }
    }
}

#[cfg(test)]
mod tests {
    use super::{ContextBarFit, ENVIRONMENT_MIN, PROD_BADGE, PanelAreaFit, can_split, fit, has_room_for_tree, longest_name};
    use req_core::editor_panel_id::EditorPanelId;
    use req_core::editor_panel_layout::{EditorPanelLayout, SplitAxis};

    const ONE: EditorPanelId = EditorPanelId(1);
    const TWO: EditorPanelId = EditorPanelId(2);
    const THREE: EditorPanelId = EditorPanelId(3);

    /// 1 beside (2 over 3): needs 801 x 641.
    fn nested() -> EditorPanelLayout {
        let mut layout = EditorPanelLayout::Panel(ONE);
        assert!(layout.split(ONE, TWO, SplitAxis::Row, false) && layout.split(TWO, THREE, SplitAxis::Column, false));
        layout
    }

    #[test]
    fn panels_show_from_exactly_their_minimum_on() {
        let mut two = EditorPanelLayout::Panel(ONE);
        two.split(ONE, TWO, SplitAxis::Row, false);
        assert_eq!([fit(&two, (801., 320.)), fit(&two, (800., 320.)), fit(&two, (801., 319.))], [PanelAreaFit::Tree, PanelAreaFit::FocusedOnly, PanelAreaFit::FocusedOnly]);
        assert_eq!([fit(&nested(), (801., 641.)), fit(&nested(), (801., 640.)), fit(&nested(), (800., 641.))], [PanelAreaFit::Tree, PanelAreaFit::FocusedOnly, PanelAreaFit::FocusedOnly]);
    }

    #[test]
    fn the_tree_gives_way_only_in_the_smallest_windows() {
        // 760 and 1000 wide, with a chat of 400; the tree takes 260.
        assert_eq!([has_room_for_tree(360., 260., false), has_room_for_tree(600., 260., false), has_room_for_tree(760., 260., false)], [false, true, true]);
        assert_eq!([has_room_for_tree(600., 260., true), has_room_for_tree(700., 260., true)], [false, true]);
    }

    #[test]
    fn long_names_give_way_before_short_ones() {
        assert_eq!(longest_name(vec![200., 50., 180.], 250.), 100.);
        assert_eq!(longest_name(vec![200., 50.], 250.), f32::INFINITY);
        assert_eq!(longest_name(vec![200., 50.], -10.), 0.);
    }

    #[test]
    fn a_single_panel_is_shown_in_any_window() {
        assert_eq!(fit(&EditorPanelLayout::Panel(ONE), (150., 100.)), PanelAreaFit::Tree);
    }

    #[test]
    fn splitting_needs_room_for_one_more() {
        let one = EditorPanelLayout::Panel(ONE);
        // 1060 x 900 with and without a sidebar of 260.
        assert!(!can_split(&one, ONE, SplitAxis::Row, None, (800., 900.)) && can_split(&one, ONE, SplitAxis::Row, None, (1060., 900.)));
        assert!(can_split(&one, ONE, SplitAxis::Column, None, (800., 641.)) && !can_split(&one, ONE, SplitAxis::Column, None, (1060., 640.)));
        // Beside the stacked ones there is only half of the width.
        assert!(can_split(&nested(), TWO, SplitAxis::Row, None, (1202., 641.)) && !can_split(&nested(), TWO, SplitAxis::Row, None, (1201., 641.)));
    }

    #[test]
    fn a_panel_that_leaves_gives_its_room() {
        assert!(!can_split(&nested(), ONE, SplitAxis::Row, None, (801., 641.)));
        // 3 closes: what is left is 1, the new one and 2 in one row.
        assert!(!can_split(&nested(), ONE, SplitAxis::Row, Some(THREE), (1201., 641.)) && can_split(&nested(), ONE, SplitAxis::Row, Some(THREE), (1202., 320.)));
    }

    #[test]
    fn the_environment_always_has_its_room() {
        for width in [200., 400., 687., 1200.] {
            for scale in [0.9, 1.2] {
                for production in [false, true] {
                    let bar = ContextBarFit::new(width, production, scale);
                    let least = (ENVIRONMENT_MIN + if production { PROD_BADGE } else { 0. }) * scale;
                    assert!(bar.environment_w >= least, "{width} {scale} {production}: {bar:?}");
                    assert!(bar.project_w + bar.environment_w <= (width - 24.).max(least), "{width} {scale} {production}: {bar:?}");
                }
            }
        }
    }

    #[test]
    fn the_breadcrumb_goes_before_the_project_name() {
        assert!(ContextBarFit::new(400., true, 1.2).breadcrumb && ContextBarFit::new(687., false, 1.).breadcrumb);
        let narrow = ContextBarFit::new(240., true, 1.);
        assert!(!narrow.breadcrumb && narrow.project_w >= 40., "{narrow:?}");
    }
}
