//! Where the list of a picker opens: under its button, or as far up as the window needs to show all of it.

use gpui_kit::*;

const GAP: f32 = 4.;

/// For a `relative()` holder of the button, which is `button_h` high. `right`: both end at the same right edge.
pub fn popup_below(button_h: f32, right: bool, popup: impl IntoElement) -> Deferred {
    let place = div().absolute().top(px(button_h + GAP));
    let (place, corner) = if right { (place.right_0(), Anchor::TopRight) } else { (place.left_0(), Anchor::TopLeft) };
    deferred(place.child(anchored().anchor(corner).snap_to_window_with_margin(px(8.)).child(popup))).with_priority(10)
}
