//! Right side of the panel editor: the response as a tree whose lines fill the paths when
//! clicked, and the chart the current rule would draw from it.

use super::panel_chart::panel_chart;
use super::panel_editor::{Loaded, PanelEditor, PanelKind};
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::input::InputState;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::dashboard_panel_extract::extract;
use req_core::dashboard_panel_store::ChartKind;
use req_core::json_path_pick::{LeafKind, TreeLine, split_at_index, tree_lines};
use req_core::response_value_rule::ValueSource;

const MAX_LINES: usize = 300;

impl PanelEditor {
    /// A click on a response line: a stat takes the path as its value; a series takes the list
    /// the line is in, and the field as Y (a number) or X (a text).
    fn pick(&mut self, line: &TreeLine, window: &mut Window, cx: &mut Context<Self>) {
        if self.kind == PanelKind::Value {
            self.source = ValueSource::Body;
            self.path.update(cx, |input, cx| input.set_value(line.path.clone(), window, cx));
            return cx.notify();
        }
        let mut set = |input: &Entity<InputState>, text: &str| input.update(cx, |input, cx| input.set_value(text.to_string(), window, cx));
        if self.chart == ChartKind::Stat {
            set(&self.value, &line.path);
        } else if let Some((items, field)) = split_at_index(&line.path) {
            match line.kind {
                LeafKind::Number => set(&self.y, &field),
                LeafKind::Text => set(&self.x, &field),
                _ => {}
            }
            set(&self.items, &items);
            // A series replaces the single value of a line chart.
            set(&self.value, "");
        } else if self.chart == ChartKind::Line && line.kind == LeafKind::Number {
            set(&self.value, &line.path);
        }
        cx.notify();
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tk = tokens(cx);
        let frame = v_flex()
            .id("panel-response")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(space::SM)
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border)
            .text_size(px(text_size::caption()));
        let body = match &self.response {
            None if self.kind == PanelKind::Value => return frame.child(div().text_color(tk.text_tertiary).child(if self.request.is_some() { "Loading the stored response…" } else { "Pick a saved request to see its last stored response." })),
            None => return frame.child(div().text_color(tk.text_tertiary).child("Press Run to see the response, then click a field to use its path.")),
            Some(Err(error)) => return frame.child(div().text_color(if self.kind == PanelKind::Value { tk.text_secondary } else { tk.danger }).child(error.clone())),
            Some(Ok(loaded)) if self.kind == PanelKind::Value && self.source == ValueSource::Header => return frame.children(self.header_lines(&loaded.headers, cx)),
            Some(Ok(Loaded { json: Some(body), .. })) => body,
            Some(Ok(_)) => return frame.child(div().text_color(tk.text_secondary).child("The response is not JSON. A header can still be read.")),
        };
        frame.children(tree_lines(body, MAX_LINES).into_iter().enumerate().map(|(index, line)| {
            let color = match line.kind {
                LeafKind::Number => tk.accent_text,
                LeafKind::Text => tk.text,
                _ => tk.text_secondary,
            };
            div()
                .id(("panel-line", index))
                .flex_none()
                .pl(px(6. + line.depth as f32 * 12.))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(|s| s.bg(tk.hover))
                .truncate()
                .text_color(color)
                .child(line.label.clone())
                .on_click(cx.listener(move |this, _, window, cx| this.pick(&line, window, cx)))
        }))
    }

    fn header_lines(&self, headers: &[(String, String)], cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let tk = tokens(cx);
        let line = |(index, (name, value)): (usize, &(String, String))| {
            let picked = name.clone();
            div().id(("panel-header", index)).flex_none().px(space::XS).rounded(px(radius::SM)).cursor_pointer().hover(|s| s.bg(tk.hover)).truncate().child(format!("{name}: {value}")).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.path.update(cx, |input, cx| input.set_value(picked.clone(), window, cx));
                    cx.notify();
                },
            ))
        };
        headers.iter().enumerate().map(line).collect()
    }

    pub(super) fn render_preview(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let preview = match &self.response {
            _ if self.kind == PanelKind::Value => self.render_value_preview(cx),
            Some(Ok(Loaded { json: Some(body), .. })) => match extract(&self.rule(cx), body) {
                Ok(points) => panel_chart("panel-preview", "preview", self.chart, points.into_iter().map(|p| (p.x, p.y)).collect(), cx),
                Err(err) => div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(format!("{err:#}")).into_any_element(),
            },
            _ => div().text_size(px(text_size::caption())).text_color(tk.text_tertiary).child("The preview appears after Run.").into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(space::MD)
            .child(self.render_tree(cx))
            .child(v_flex().flex_none().h(px(150.)).p(space::SM).rounded(px(radius::MD)).border_1().border_color(tk.border).child(preview))
    }
}
