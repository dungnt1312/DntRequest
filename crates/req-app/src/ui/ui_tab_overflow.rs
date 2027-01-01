//! Which `underline_tab`s of a strip have room, so that a strip never takes a second row: the rest goes into the menu
//! of a "more" button at its end. The widths are measured, since a panel can be narrower than its tabs.

use crate::design_tokens::{control, space, text_size};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

/// Width of one line of text in the font of the app.
pub fn text_width(text: &str, size: f32, weight: FontWeight, cx: &App) -> f32 {
    let system = cx.text_system();
    let font = system.resolve_font(&Font { weight, ..font(cx.theme().font_family.clone()) });
    text.chars().map(|c| system.advance(font, px(size), c).map_or(size, |advance| f32::from(advance.width))).sum()
}

/// Measured as if active, so that the strip does not change when another tab is chosen.
fn tab_width(label: &str, cx: &App) -> f32 {
    text_width(label, text_size::body(), FontWeight::SEMIBOLD, cx) + f32::from(space::XL)
}

pub fn tabs_width<'a>(labels: impl IntoIterator<Item = &'a str>, cx: &App) -> f32 {
    labels.into_iter().map(|label| tab_width(label, cx)).sum()
}

/// For (label, must stay) tabs in `room` pixels: which ones to show. When some are not, there is room left for the
/// "more" button.
pub fn tabs_that_fit(tabs: &[(&str, bool)], room: f32, cx: &App) -> Vec<bool> {
    let measured: Vec<_> = tabs.iter().map(|(label, stays)| (tab_width(label, cx), *stays)).collect();
    fitting(&measured, room, control::SM)
}

/// `tabs`: (width, must stay).
fn fitting(tabs: &[(f32, bool)], room: f32, more: f32) -> Vec<bool> {
    if tabs.iter().map(|(width, _)| width).sum::<f32>() <= room {
        return vec![true; tabs.len()];
    }
    let mut left = room - more - tabs.iter().filter(|(_, stays)| *stays).map(|(width, _)| width).sum::<f32>();
    tabs.iter()
        .map(|&(width, stays)| {
            if stays {
                return true;
            }
            // After the first one without room no later one is shown: the order stays readable.
            left = if width <= left { left - width } else { -1. };
            left >= 0.
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::fitting;

    #[test]
    fn all_tabs_show_when_they_fit() {
        assert_eq!(fitting(&[(50., true), (50., false)], 100., 24.), [true, true]);
        assert_eq!(fitting(&[], 0., 24.), [] as [bool; 0]);
    }

    #[test]
    fn the_last_tabs_make_room_for_the_more_button() {
        let tabs = [(50., true), (50., false), (50., false), (20., false)];
        assert_eq!(fitting(&tabs, 150., 24.), [true, true, false, false], "20 px would fit, but come after a hidden one");
        assert_eq!(fitting(&tabs, 124., 24.), [true, true, false, false]);
        assert_eq!(fitting(&tabs, 123., 24.), [true, false, false, false]);
    }

    #[test]
    fn the_active_tab_and_a_warning_stay() {
        assert_eq!(fitting(&[(50., false), (50., false), (50., true)], 130., 24.), [true, false, true]);
        assert_eq!(fitting(&[(50., false), (50., true)], 40., 24.), [false, true]);
    }
}
