//! The list drawn under the input being typed in.

use super::super::Workbench;
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::dynamic_values::DYNAMIC_VALUES;

impl Workbench {
    pub(crate) fn render_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let suggest = self.suggest.as_ref()?;
        let tk = tokens(cx);
        let rows = suggest.items.iter().enumerate().map(|(index, item)| {
            let secret = suggest.variable && matches!(self.vars.vars.get(item), Some(None));
            let meaning = suggest.variable.then(|| DYNAMIC_VALUES.iter().find(|(name, _)| name == item)).flatten().map(|(_, text)| *text);
            h_flex()
                .id(("suggestion", index))
                .gap(space::LG)
                .justify_between()
                .px(space::MD)
                .py(space::XS)
                .rounded(px(radius::MD))
                .cursor_pointer()
                .when(index == suggest.selected, |d| d.bg(tk.selected))
                .hover(|s| s.bg(tk.hover))
                .child(div().whitespace_nowrap().child(item.clone()))
                .children(meaning.map(|text| div().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(text)))
                .children(secret.then(|| div().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child("secret")))
                // On press, and without the default: the input must keep the keyboard.
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.accept_suggestion(index, window, cx);
                }))
        });
        let panel = v_flex()
            .id("suggestions")
            .occlude()
            .min_w(px(220.))
            .p(space::XS)
            .rounded(px(radius::LG))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .text_color(tk.text)
            .text_size(px(text_size::body()))
            .shadow_lg()
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.suggest = None;
                cx.notify();
            }));
        Some(deferred(anchored().position(suggest.at).snap_to_window_with_margin(px(8.)).child(panel)).with_priority(16).into_any_element())
    }
}
