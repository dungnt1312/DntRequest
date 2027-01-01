//! Raw view: the body exactly as received (never filtered), with a note when it is large.

use crate::design_tokens::space;
use super::super::response_state::ResponsePanel;
use super::note;
use gpui_kit::component::v_flex;
use gpui_kit::*;

impl ResponsePanel {
    pub(super) fn render_raw(&self, cx: &mut Context<Self>) -> AnyElement {
        let large = self.rows.as_ref().map(|_| note("Large body: only the visible lines are drawn. Use the filter in Pretty to find text.", cx));
        v_flex().size_full().gap(space::XS).children(large).child(div().flex_1().min_h_0().child(self.render_text(cx))).into_any_element()
    }
}
