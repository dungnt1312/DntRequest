//! The middle of the header: a button that looks like a search field and opens quick open (the command palette is the
//! same overlay, after ">"). It gives way when the window gets narrow, so that nothing ever reaches the caption
//! buttons.

use crate::app_commands::{CommandId, command, key_parts, with_shortcut};
use crate::app_root::AppRoot;
use crate::app_root_overlays::Overlay;
use crate::design_tokens::{WINDOW_CONTROLS_W, control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use crate::ui::ui_keycaps::key_caps;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const PROMPT: &str = "Search requests or run a command";
const FIELD_W: f32 = 420.;
/// Below this the field has no room for the prompt and the keys, below the second one for no word at all.
const FIELD_WITH_KEYS_W: f32 = 300.;
const FIELD_MIN_W: f32 = 100.;
/// Everything of the header that never changes its width: logo, icon buttons, the count of Approvals, paddings and gaps.
const FIXED_W: f32 = 224.;
const MONITOR_LABEL_W: f32 = 58.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SearchLook {
    Field { keys: bool },
    Icon,
}

/// What fits into a header of this width.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct HeaderFit {
    pub search: SearchLook,
    pub monitor_label: bool,
}

impl HeaderFit {
    /// `profile_w`: room for the chip of the profile, 0 without one.
    pub fn new(window_w: f32, profile_w: f32) -> Self {
        let window_w = window_w - profile_w;
        let monitor_label = window_w >= 860.;
        let room = window_w - WINDOW_CONTROLS_W - FIXED_W - if monitor_label { MONITOR_LABEL_W } else { 0. };
        let search = if room < FIELD_MIN_W { SearchLook::Icon } else { SearchLook::Field { keys: room >= FIELD_WITH_KEYS_W } };
        Self { search, monitor_label }
    }
}

impl AppRoot {
    pub(crate) fn render_header_search(&self, look: SearchLook, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let tip = with_shortcut(PROMPT, CommandId::QuickOpen);
        let keys = command(CommandId::QuickOpen).default_keys.first().map(|keys| key_caps(&key_parts(keys), cx));
        h_flex()
            .id("header-search")
            .h(px(control::SM))
            .min_w(px(control::SM))
            .items_center()
            .gap(space::SM)
            .rounded(px(radius::MD))
            .border_1()
            .cursor_pointer()
            .text_size(px(text_size::caption()))
            .text_color(tk.text_secondary)
            .hover(|s| s.text_color(tk.text).bg(tk.fill_secondary))
            .map(|d| match look {
                SearchLook::Icon => d.flex_none().w(px(control::SM)).justify_center().border_color(transparent_black()).text_color(tk.text).child(button_icon("search", icon::LG)),
                SearchLook::Field { keys: with_keys } => d
                    .flex_shrink_1()
                    .w(px(FIELD_W))
                    .px(space::MD)
                    .border_color(tk.border)
                    .bg(tk.canvas)
                    .child(button_icon("search", icon::SM).flex_none())
                    .child(div().flex_1().min_w_0().truncate().child(PROMPT))
                    .when(with_keys, |d| d.children(keys)),
            })
            // It would cover the list the click opens.
            .when(self.overlay != Some(Overlay::QuickOpen), |d| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .on_click(cx.listener(|root, _, window, cx| root.toggle_quick_open("", window, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::{HeaderFit, SearchLook};
    use crate::design_tokens::PROFILE_CHIP_MAX_W;

    #[test]
    fn the_search_field_gives_way_in_a_narrow_window() {
        let look = |width| HeaderFit::new(width, 0.).search;
        assert_eq!(look(1500.), SearchLook::Field { keys: true });
        // The smallest window the app allows still has room for all of it.
        assert_eq!(HeaderFit::new(760., 0.), HeaderFit { search: SearchLook::Field { keys: true }, monitor_label: false });
        // With the chip of a profile it keeps its words and gives up the keys.
        assert_eq!(HeaderFit::new(760., PROFILE_CHIP_MAX_W), HeaderFit { search: SearchLook::Field { keys: false }, monitor_label: false });
        assert_eq!(look(600.), SearchLook::Field { keys: false });
        assert_eq!(look(440.), SearchLook::Icon);
    }
}