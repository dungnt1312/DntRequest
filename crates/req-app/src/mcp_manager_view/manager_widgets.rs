//! Small pieces shared by the pages of the MCP manager and the sections of Settings.

use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_text_field::{ui_text_area, ui_text_field};
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::mcp_tool_permissions::ToolGroup;

pub(crate) const MONO: &str = "Consolas";

pub(crate) fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(text.into())
}

/// A caption that turns red when `ok` is false.
pub(super) fn status_line(text: impl Into<SharedString>, ok: bool, cx: &App) -> Div {
    let tk = tokens(cx);
    div().text_size(px(text_size::caption())).text_color(if ok { tk.text_secondary } else { tk.danger }).child(text.into())
}

pub(super) fn heading(text: impl Into<SharedString>) -> Div {
    div().text_size(px(text_size::headline())).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// A block that is no list of settings: heading, what it is for, content.
pub(super) fn titled_block(title: &'static str, note: Option<&'static str>, content: impl IntoElement, cx: &App) -> Div {
    v_flex().w_full().gap(space::MD).child(v_flex().gap(space::XXS).child(heading(title)).children(note.map(|note| caption(note, cx)))).child(content)
}

/// First line of what was opened in the place of a list: "Back", then what it is.
pub(crate) fn back_row<T: 'static>(id: &'static str, title: impl Into<SharedString>, cx: &mut Context<T>, on_back: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static) -> Div {
    let back = ui_button(id, ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("arrow-left", icon::MD)).child("Back").on_click(cx.listener(move |this, _, window, cx| on_back(this, window, cx)));
    h_flex().flex_wrap().gap(space::LG).child(back).child(heading(title))
}

/// The groups of MCP tools as Settings > Permissions names them.
pub(crate) fn group_title(group: ToolGroup) -> &'static str {
    if group == ToolGroup::Write { "Change" } else { group.label() }
}

/// Monospace block on a filled background.
pub(super) fn code_block(cx: &App) -> Div {
    let tk = tokens(cx);
    div().w_full().min_w_0().p(space::MD).rounded(px(radius::MD)).bg(tk.fill_secondary).font_family(MONO).text_size(px(text_size::caption()))
}

pub(super) fn line_input(input: &Entity<InputState>, cx: &App) -> Div {
    div().w_full().child(ui_text_field(Input::new(input), ButtonSize::Md, cx))
}

pub(super) fn area_input(input: &Entity<TextareaState>, cx: &App) -> Div {
    div().w_full().child(ui_text_area(Textarea::new(input), cx))
}

/// A row of options of which one is active. `ids` must be unique among siblings.
pub(crate) fn segmented<T: 'static>(
    id: impl Into<SharedString>,
    options: Vec<(SharedString, bool)>,
    on_pick: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) + Clone + 'static,
    cx: &mut Context<T>,
) -> Div {
    let id: SharedString = id.into();
    let buttons: Vec<_> = options
        .into_iter()
        .enumerate()
        .map(|(index, (label, active))| {
            let pick = on_pick.clone();
            segment((id.clone(), index), label, active, cx)
                .on_click(cx.listener(move |this, _, window, cx| pick(this, index, window, cx)))
        })
        .collect();
    wrapping_segments(buttons, cx)
}
