//! Unified diff of two responses on a virtual list: removed lines in red, added ones in green.

use super::super::response_state::{Aside, ResponsePanel};
use super::{mono, row_height};
use crate::design_tokens::{space, tokens};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::text_diff::DiffKind;

pub(super) fn diff_list(count: usize, cx: &mut Context<ResponsePanel>) -> Div {
    let list = uniform_list(
        "history-diff",
        count,
        cx.processor(|this: &mut ResponsePanel, range: std::ops::Range<usize>, _, cx| {
            let tk = tokens(cx);
            let Some(Aside::History(history)) = &this.aside else { return Vec::new() };
            range
                .filter_map(|i| history.diff.get(i))
                .map(|line| {
                    let (mark, color) = match line.kind {
                        DiffKind::Same => (" ", tk.text_secondary),
                        DiffKind::Added => ("+", tk.success),
                        DiffKind::Removed => ("-", tk.danger),
                    };
                    h_flex()
                        .h(row_height())
                        .w_full()
                        .px(space::MD)
                        .text_color(color)
                        .when(line.kind != DiffKind::Same, |d| d.bg(tk.fill_secondary))
                        .child(div().flex_none().w(px(14.)).child(mark))
                        .child(div().flex_none().whitespace_nowrap().child(line.text.clone()))
                })
                .collect::<Vec<_>>()
        }),
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .size_full();
    mono(div().size_full(), cx).child(list)
}
