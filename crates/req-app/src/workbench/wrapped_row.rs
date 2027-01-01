//! A row of a form table in a panel too narrow for one line: check mark, fields in as many lines as they need, and
//! the button at the end. Without a header line, so each field says what it is by itself.

use crate::design_tokens::{control, space, tokens};
use gpui_kit::component::h_flex;
use gpui_kit::*;

const CHECK_W: f32 = 20.;
/// Two of these fit beside each other into the narrowest panel.
pub(super) const HALF: f32 = 130.;
/// This one gets a line of its own there.
pub(super) const WHOLE: f32 = 240.;

/// `fields`: with the least width of each; the fields of a line share what is left.
pub(super) fn wrapped_row(check: Option<AnyElement>, fields: Vec<(f32, AnyElement)>, remove: Option<AnyElement>, cx: &App) -> Div {
    let fields = fields.into_iter().map(|(least, field)| div().flex_grow(1.).flex_basis(px(least)).min_w_0().child(field));
    h_flex()
        .items_start()
        .gap(space::SM)
        .py(space::SM)
        .border_b_1()
        .border_color(tokens(cx).border)
        .child(h_flex().flex_none().w(px(CHECK_W)).h(px(control::MD)).items_center().children(check))
        .child(h_flex().flex_1().min_w_0().flex_wrap().gap(space::SM).children(fields))
        .child(div().flex_none().w(px(control::MD)).children(remove))
}
