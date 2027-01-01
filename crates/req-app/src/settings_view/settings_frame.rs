//! The frame of the settings window: the sections on the left over the full height, the header (title, how the last change
//! was stored, close) and the active section on the right. It has one size for every section, so switching sections (or a
//! section growing) never moves it.

use super::settings_section::GROUPS;
use super::{SettingsEvent, SettingsSection, SettingsView};
use crate::design_tokens::{ROW_H, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::button_icon;
use crate::ui::ui_modal::{MODAL_SHARE, ModalSize, modal_close_button, modal_panel};
use crate::ui::ui_toolbar::tip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Widest frame; a narrower area gets `modal_panel`'s share of it.
const FRAME_MAX_W: f32 = 1040.;
/// Height of the frame, capped by `modal_panel` in a low window.
const FRAME_H: f32 = 680.;
const HEADER_H: f32 = 52.;
const NAV_W: f32 = 200.;
/// In a frame narrower than this the sections are icons only.
const NAV_LABELS_MIN_FRAME_W: f32 = 640.;
const NAV_ICONS_W: f32 = 44.;
/// Side padding of the active section.
const PAD_X: f32 = 24.;
/// Between the groups of a section.
pub(super) const GROUP_GAP: Pixels = px(24.);

impl SettingsView {
    /// `area`: the width the window has to stand in.
    pub fn set_area_width(&mut self, area: f32, cx: &mut Context<Self>) {
        // 2: the borders of the frame.
        let frame = (area * MODAL_SHARE).min(FRAME_MAX_W) - 2.;
        self.narrow_nav = frame < NAV_LABELS_MIN_FRAME_W;
        self.content_w = frame - if self.narrow_nav { NAV_ICONS_W } else { NAV_W } - 2. * PAD_X;
        let width = self.content_w;
        self.mcp.update(cx, |mcp, _| mcp.width = width);
    }

    pub(super) fn frame(&self, body: Div, cx: &mut Context<Self>) -> Stateful<Div> {
        // An id of its own per place, so that each keeps where it was scrolled to.
        let place = format!("settings-body-{:?}-{}", self.section, self.mcp.read(cx).place());
        let body = div().id(SharedString::from(place)).flex_1().min_h_0().overflow_y_scroll().child(v_flex().w_full().px(px(PAD_X)).pt(space::XL).pb(px(PAD_X)).child(body));
        modal_panel("settings-panel", ModalSize::Medium, cx)
            .max_w(px(FRAME_MAX_W))
            .h(px(FRAME_H))
            // On the content, not on the panel: that one ends a press before it could move the keyboard, and a press beside
            // a field has to leave the field.
            .child(h_flex().track_focus(&self.focus).flex_1().min_h_0().items_start().child(self.nav(cx)).child(v_flex().flex_1().min_w_0().h_full().child(self.header(cx)).child(body)))
            .children(self.profile_menu.as_ref().map(|(menu, _)| menu.clone()))
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let close = modal_close_button("settings-close", cx).on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Close)));
        let saved = self.saved.clone().map(|saved| {
            let (name, text, color) = match saved {
                Ok(()) => ("check", "Saved".into(), tk.text_secondary),
                Err(why) => ("alert-circle", why, tk.danger),
            };
            let line = h_flex().id("settings-saved").min_w_0().gap(space::XS).text_size(px(text_size::caption())).text_color(color);
            line.child(button_icon(name, icon::SM)).child(div().min_w_0().truncate().child(text.clone())).when(name != "check", |d| d.tooltip(tip(text)))
        });
        h_flex()
            .flex_none()
            .h(px(HEADER_H))
            .gap(space::MD)
            .pl(px(PAD_X))
            .pr(space::LG)
            .border_b_1()
            .border_color(tk.border)
            .child(div().flex_1().min_w(px(120.)).truncate().text_size(px(text_size::scaled(16.))).font_weight(FontWeight::SEMIBOLD).child(self.section.label()))
            .children(saved)
            .child(close)
    }

    fn nav(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let line = || div().flex_none().h(px(1.)).m(space::MD).bg(tk.border);
        let mut parts: Vec<AnyElement> = Vec::new();
        for (index, (title, sections)) in GROUPS.into_iter().enumerate() {
            parts.push(match (title.is_empty(), self.narrow_nav) {
                (false, false) => div().px(space::MD).pt(space::LG).pb(space::XS).text_size(px(text_size::caption())).font_weight(FontWeight::SEMIBOLD).text_color(tk.text_secondary).child(title).into_any_element(),
                (false, true) if index == 0 => div().h(space::XS).into_any_element(),
                _ => line().into_any_element(),
            });
            parts.extend(sections.iter().map(|section| self.nav_row(*section, cx).into_any_element()));
        }
        v_flex()
            .id("settings-nav")
            .flex_none()
            .w(px(if self.narrow_nav { NAV_ICONS_W } else { NAV_W }))
            .h_full()
            .overflow_y_scroll()
            .gap(space::XXS)
            .px(space::MD)
            .py(space::XS)
            .bg(tk.surface)
            .border_r_1()
            .border_color(tk.border)
            .children(parts)
    }

    fn nav_row(&self, section: SettingsSection, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let active = section == self.section;
        let line = tk.accent_text;
        h_flex()
            .id(SharedString::from(format!("settings-nav-{section:?}")))
            .flex_none()
            .h(px(ROW_H))
            .gap(space::MD)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(transparent_black())
            .tab_index(0)
            .focus_visible(move |s| s.border_color(line))
            .cursor_pointer()
            .when(active, |d| d.bg(tk.selected).text_color(tk.text).font_weight(FontWeight::SEMIBOLD))
            .when(!active, |d| d.text_color(tk.text_secondary).hover(|h| h.bg(tk.hover).text_color(tk.text)))
            .child(button_icon(section.icon(), icon::MD))
            .map(|d| if self.narrow_nav { d.justify_center().tooltip(tip(section.label())) } else { d.px(space::MD).child(section.label()) })
            .on_click(cx.listener(move |this, _, window, cx| this.show_section(section, window, cx)))
    }
}
