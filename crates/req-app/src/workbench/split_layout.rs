//! The request and the response share the space under the URL: stacked or side by side, with a
//! divider to drag. Both choices are remembered. A panel too narrow for both side by side shows them stacked meanwhile,
//! one too low for both stacked shows them side by side.

use super::{Workbench, WorkbenchEvent};
use crate::design_tokens::{CONTEXT_BAR_H, TAB_BAR_H, tokens};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const DIVIDER: f32 = 7.;
/// Smallest (request, response) sizes: heights when stacked, widths side by side.
const MIN_STACKED: (f32, f32) = (130., 140.);
const MIN_SIDE: (f32, f32) = (400., 280.);
/// A panel lower than this has no room for both heights.
const LOW_PANEL: f32 = 420.;
/// The heights there, when it is also too narrow for side by side: the section tabs with one whole row of a table, and
/// the two bars of a response.
const MIN_STACKED_LOW: (f32, f32) = (112., 64.);
/// Tabs, context bar and request line: what a panel shows above the split.
const ABOVE_SPLIT: f32 = TAB_BAR_H + CONTEXT_BAR_H + 68.;

pub(super) struct Split {
    /// Share of the request; `None` = the default.
    pub share: Option<f32>,
    pub side_by_side: bool,
}

impl Split {
    pub(super) fn new(share: Option<f32>, side_by_side: bool) -> Self {
        Self { share: share.filter(|s| s.is_finite()), side_by_side }
    }
}

/// The workbench whose divider is dragged; GPUI gives a drag to every split.
struct SplitDrag(EntityId);

/// The share for a pointer `at` pixels into `total`, keeping both minimum sizes when they fit.
fn share_at(at: f32, total: f32, (first, second): (f32, f32)) -> f32 {
    let usable = (total - DIVIDER).max(1.);
    if usable <= first + second {
        return first / (first + second);
    }
    at.clamp(first, usable - second) / usable
}

fn stacked_least(panel_h: f32) -> (f32, f32) {
    if panel_h < LOW_PANEL { MIN_STACKED_LOW } else { MIN_STACKED }
}

/// Of the request in a panel this high: the remembered share, as far as both parts stay usable.
fn stacked_share(saved: Option<f32>, panel_h: f32) -> f32 {
    let split_h = (panel_h - ABOVE_SPLIT).max(0.);
    share_at(saved.unwrap_or(0.46) * (split_h - DIVIDER), split_h, stacked_least(panel_h))
}

fn shown_side_by_side(chosen: bool, (panel_w, panel_h): (f32, f32)) -> bool {
    (chosen || panel_h < LOW_PANEL) && panel_w >= MIN_SIDE.0 + DIVIDER + MIN_SIDE.1
}

impl Workbench {
    /// As shown, whatever was chosen.
    pub(super) fn is_side_by_side(&self) -> bool {
        shown_side_by_side(self.split.side_by_side, self.size)
    }

    fn request_share(&self) -> f32 {
        if self.is_side_by_side() { self.split.share.unwrap_or(0.5).clamp(0.1, 0.9) } else { stacked_share(self.split.share, self.size.1) }
    }

    /// The widths of the request and of the response part: their toolbars fit themselves to them.
    pub(super) fn pane_widths(&self) -> (f32, f32) {
        if !self.is_side_by_side() {
            return (self.size.0, self.size.0);
        }
        let usable = self.size.0 - DIVIDER;
        let request = (usable * self.request_share()).clamp(MIN_SIDE.0, usable - MIN_SIDE.1);
        (request, usable - request)
    }

    pub(crate) fn toggle_layout(&mut self, cx: &mut Context<Self>) {
        let wanted = !self.is_side_by_side();
        if shown_side_by_side(wanted, self.size) != wanted {
            let why = if wanted { "This panel is too narrow to show request and response side by side." } else { "This panel is too low to stack request and response." };
            return ui_toast::show(Toast::info(why), cx);
        }
        self.split.side_by_side = wanted;
        cx.emit(WorkbenchEvent::StateChanged);
        cx.notify();
    }

    pub(super) fn render_split(&self, request: AnyElement, response: AnyElement, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let source = cx.entity_id();
        let side = self.is_side_by_side();
        let least = if side { MIN_SIDE } else { stacked_least(self.size.1) };
        let share = self.request_share();
        // In a low panel the share alone decides: with something more above the split, neither part may be cut off.
        let (min_first, min_second) = if !side && self.size.1 < LOW_PANEL { (0., 0.) } else { least };
        let pane = |content: AnyElement, grow: f32, min: f32| {
            let mut pane = div().relative().overflow_hidden().flex_basis(px(0.)).child(content);
            pane.style().flex_grow = Some(grow);
            pane.style().flex_shrink = Some(1.);
            pane.when(side, |d| d.h_full().min_w(px(min))).when(!side, |d| d.w_full().min_h(px(min)))
        };
        let divider = div()
            .id("split-divider")
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .when(side, |d| d.w(px(DIVIDER)).h_full().cursor_col_resize().child(div().w(px(1.)).h_full().bg(tk.border)))
            .when(!side, |d| d.h(px(DIVIDER)).w_full().cursor_row_resize().child(div().h(px(1.)).w_full().bg(tk.border)))
            .hover(|s| s.bg(tk.selected))
            .on_drag(SplitDrag(source), |_, _, _, cx| cx.new(|_| Empty));
        div()
            .id("split")
            .flex()
            .size_full()
            .when(!side, |d| d.flex_col())
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<SplitDrag>, _, cx| {
                if event.drag(cx).0 != source {
                    return;
                }
                let (at, total) = if side {
                    (event.event.position.x - event.bounds.left(), event.bounds.size.width)
                } else {
                    (event.event.position.y - event.bounds.top(), event.bounds.size.height)
                };
                let share = share_at(at.into(), total.into(), least);
                if this.split.share != Some(share) {
                    this.split.share = Some(share);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(move |_, drag: &SplitDrag, _, cx| {
                if drag.0 == source {
                    cx.emit(WorkbenchEvent::StateChanged);
                }
            }))
            .child(pane(request, share, min_first))
            .child(divider)
            .child(pane(response, 1. - share, min_second))
    }
}

#[cfg(test)]
mod tests {
    use super::{ABOVE_SPLIT, DIVIDER, MIN_STACKED, MIN_STACKED_LOW, share_at, shown_side_by_side, stacked_share};
    use crate::design_tokens::EDITOR_PANEL_MIN_H;

    #[test]
    fn the_divider_keeps_both_minimums() {
        assert_eq!(share_at(0., 1007., (320., 280.)), 0.32);
        assert_eq!(share_at(5000., 1007., (320., 280.)), 0.72);
        assert_eq!(share_at(500., 1007., (320., 280.)), 0.5);
        // Too small for both: split in proportion.
        assert_eq!(share_at(10., 300., (300., 100.)), 0.75);
    }

    /// The heights of the request and the response in a panel this high.
    fn heights(saved: Option<f32>, panel_h: f32) -> (f32, f32) {
        let (share, usable) = (stacked_share(saved, panel_h), panel_h - ABOVE_SPLIT - DIVIDER);
        ((share * usable).round(), ((1. - share) * usable).round())
    }

    #[test]
    fn both_parts_stay_usable_in_every_allowed_height() {
        for panel_h in [EDITOR_PANEL_MIN_H, 356., 419., 420., 476., 900.] {
            let least = if panel_h < 420. { MIN_STACKED_LOW } else { MIN_STACKED };
            // Also with a share that was dragged in a much higher panel.
            for saved in [None, Some(0.1), Some(0.9)] {
                let (request, response) = heights(saved, panel_h);
                assert!(request >= least.0 && response >= least.1, "{panel_h} {saved:?}: {request} {response}");
            }
        }
        assert_eq!(heights(Some(0.5), 941.), (400., 400.));
    }

    #[test]
    fn a_low_panel_goes_side_by_side_when_it_is_wide_enough() {
        assert_eq!([(1200., 419.), (687., 419.), (686., 419.), (1200., 420.)].map(|size| shown_side_by_side(false, size)), [true, true, false, false]);
        assert_eq!([(1200., 900.), (686., 900.)].map(|size| shown_side_by_side(true, size)), [true, false]);
    }
}
