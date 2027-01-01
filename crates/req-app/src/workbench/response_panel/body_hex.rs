//! Hex view of a binary body: the first 64 KB on a virtual list.

use crate::design_tokens::space;
use super::super::response_state::ResponsePanel;
use super::body_pretty::{code_box, text_list};
use super::{fmt_size, mono, note};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::hex_dump::{HEX_PREVIEW_BYTES, hex_row, hex_row_count};

impl ResponsePanel {
    pub(super) fn render_hex(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(data) = self.shown.as_ref().map(|s| &s.data) else { return div().into_any_element() };
        let length = data.body_len();
        let shown = if length > HEX_PREVIEW_BYTES { format!(", first {} shown", fmt_size(HEX_PREVIEW_BYTES)) } else { String::new() };
        let list = text_list(
            "response-hex",
            hex_row_count(data.body.len()),
            false,
            |this: &Self, i| this.shown.as_ref().map(|s| (None, hex_row(&s.data.body, i))),
            cx,
        );
        v_flex()
            .size_full()
            .gap(space::XS)
            .child(note(format!("Binary body, {}{shown}. \"Save to file\" keeps all of it.", fmt_size(length)), cx))
            .child(div().flex_1().min_h_0().child(mono(code_box(cx), cx).p(space::MD).child(list.flex_1().min_h_0())))
            .into_any_element()
    }
}
