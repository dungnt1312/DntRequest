//! The filter row: who, which group of tools, how it ended. One choice each.

use super::{ActivityView, Filters};
use crate::design_tokens::{space, text_size, tokens};
use crate::monitor_view::monitor_format::count;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use gpui_kit::component::h_flex;
use gpui_kit::*;

type Choice = (Option<&'static str>, &'static str);

const CALLERS: [Choice; 3] = [(None, "All agents"), (Some("chat"), "AI chat"), (Some("mcp"), "MCP agents")];
const GROUPS: [Choice; 6] = [(None, "All tools"), (Some("Read"), "Read"), (Some("Write"), "Write"), (Some("Send"), "Send"), (Some("Delete"), "Delete"), (Some("External"), "External")];
const OUTCOMES: [Choice; 5] = [(None, "All outcomes"), (Some("done"), "Done"), (Some("proposed"), "Proposed"), (Some("refused"), "Refused"), (Some("failed"), "Failed")];

impl ActivityView {
    fn choices(&self, id: &'static str, choices: &[Choice], field: fn(&mut Filters) -> &mut Option<&'static str>, current: Option<&'static str>, cx: &mut Context<Self>) -> Div {
        let buttons: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(index, (value, label))| {
                let value = *value;
                segment((id, index), *label, current == value, cx).on_click(cx.listener(move |this, _, _, cx| {
                    *field(&mut this.filters) = value;
                    this.changed(cx);
                }))
            })
            .collect();
        wrapping_segments(buttons, cx)
    }

    pub(super) fn render_filters(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let reset = (!self.filters.is_empty()).then(|| {
            ui_button("activity-reset", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).child("Reset").on_click(cx.listener(|this, _, _, cx| {
                this.filters = Filters::default();
                this.changed(cx);
            }))
        });
        h_flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(space::LG)
            .child(self.choices("activity-caller", &CALLERS, |f| &mut f.caller, self.filters.caller, cx))
            .child(self.choices("activity-group", &GROUPS, |f| &mut f.group, self.filters.group, cx))
            .child(self.choices("activity-outcome", &OUTCOMES, |f| &mut f.outcome, self.filters.outcome, cx))
            .children(reset)
            .child(div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_tertiary).child(format!("{} {}", count(self.total), if self.total == 1 { "call" } else { "calls" })))
    }
}
