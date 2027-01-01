//! "Try tool": a form made from the tool's input schema (or raw JSON), run as the user, and the result as JSON.

use crate::design_tokens::{icon, space};
use super::manager_widgets::{area_input, back_row, caption, code_block, line_input, segmented, status_line};
use super::{McpManagerView, Place};
use crate::mcp_runtime::McpRuntime;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::mcp_client::McpToolInfo;
use req_core::mcp_tool_form::{FieldKind, FormField, form_arguments, form_fields};
use std::time::Instant;

/// More lines than this are cut in the viewer ("Copy result" has everything).
const MAX_SHOWN_LINES: usize = 300;
const MAX_LINE_CHARS: usize = 400;

enum FieldInput {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
    /// Booleans and enums; `None` = not set.
    Pick(Vec<String>, Option<usize>),
}

pub(super) struct TryTool {
    server: String,
    tool: McpToolInfo,
    fields: Vec<FormField>,
    inputs: Vec<FieldInput>,
    raw: Entity<TextareaState>,
    raw_mode: bool,
    running: Option<Instant>,
    /// (result text, ok, milliseconds).
    result: Option<(String, bool, u128)>,
}

impl TryTool {
    fn values(&self, cx: &App) -> Vec<String> {
        self.inputs
            .iter()
            .map(|input| match input {
                FieldInput::Line(state) => state.read(cx).value().to_string(),
                FieldInput::Area(state) => state.read(cx).value().to_string(),
                FieldInput::Pick(options, picked) => picked.map(|i| options[i].clone()).unwrap_or_default(),
            })
            .collect()
    }

    fn arguments(&self, cx: &App) -> Result<serde_json::Value, String> {
        if !self.raw_mode {
            return form_arguments(&self.fields, &self.values(cx)).map_err(|e| e.to_string());
        }
        let text = self.raw.read(cx).value().to_string();
        serde_json::from_str::<serde_json::Value>(&text).ok().filter(|v| v.is_object()).ok_or_else(|| "The arguments must be a JSON object.".to_string())
    }
}

impl McpManagerView {
    pub(super) fn open_try(&mut self, server: String, tool: McpToolInfo, window: &mut Window, cx: &mut Context<Self>) {
        let fields = form_fields(&tool.input_schema);
        let inputs = fields
            .iter()
            .map(|field| match &field.kind {
                FieldKind::Boolean => FieldInput::Pick(vec!["true".into(), "false".into()], None),
                FieldKind::Choice(options) => FieldInput::Pick(options.clone(), None),
                FieldKind::Json => FieldInput::Area(cx.new(|cx| TextareaState::new(window, cx).rows(3).placeholder("JSON"))),
                _ => FieldInput::Line(cx.new(|cx| InputState::new(window, cx))),
            })
            .collect();
        let raw = cx.new(|cx| TextareaState::new(window, cx).rows(8));
        raw.update(cx, |state, cx| state.set_value("{}", window, cx));
        self.go(Place::Try(Box::new(TryTool { server, tool, fields, inputs, raw, raw_mode: false, running: None, result: None })), cx);
    }

    fn try_mut(&mut self) -> Option<&mut TryTool> {
        match &mut self.place {
            Place::Try(tool) => Some(tool),
            _ => None,
        }
    }

    fn run_tool(&mut self, cx: &mut Context<Self>) {
        let hub = cx.global::<McpRuntime>().hub.clone();
        let Place::Try(panel) = &mut self.place else { return };
        if panel.running.is_some() {
            return;
        }
        let arguments = match panel.arguments(cx) {
            Ok(arguments) => arguments,
            Err(error) => {
                panel.result = Some((error, false, 0));
                cx.notify();
                return;
            }
        };
        let started = Instant::now();
        (panel.running, panel.result) = (Some(started), None);
        let (server, tool) = (panel.server.clone(), panel.tool.name.clone());
        let task = cx.background_spawn(async move { hub.call_as_user(&server, &tool, &arguments) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                // The panel may have been closed or reopened meanwhile.
                let Some(panel) = this.try_mut().filter(|p| p.running == Some(started)) else { return };
                let millis = started.elapsed().as_millis();
                panel.running = None;
                panel.result = Some(match result {
                    Ok(value) => (format!("{value:#}"), value["isError"] != true, millis),
                    Err(error) => (format!("{error:#}"), false, millis),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn field_row(&self, index: usize, field: &FormField, input: &FieldInput, cx: &mut Context<Self>) -> Div {
        let required = if field.required { " · required" } else { "" };
        let control = match input {
            FieldInput::Line(state) => line_input(state, cx),
            FieldInput::Area(state) => area_input(state, cx),
            FieldInput::Pick(options, picked) => segmented(
                format!("mcp-pick-{index}"),
                options.iter().enumerate().map(|(i, o)| (o.clone().into(), *picked == Some(i))).collect(),
                move |this: &mut Self, choice, _, cx| {
                    if let Some(FieldInput::Pick(_, picked)) = this.try_mut().and_then(|p| p.inputs.get_mut(index)) {
                        // Clicking the chosen one again unsets it.
                        *picked = if *picked == Some(choice) { None } else { Some(choice) };
                        cx.notify();
                    }
                },
                cx,
            ),
        };
        v_flex()
            .gap(space::XS)
            .child(h_flex().gap(space::MD).child(div().font_weight(FontWeight::MEDIUM).child(field.name.clone())).child(caption(format!("{}{required}", field.type_label()), cx)))
            .when(!field.description.is_empty(), |d| d.child(caption(field.description.clone(), cx)))
            .child(control)
    }

    pub(super) fn try_tool(&self, panel: &TryTool, cx: &mut Context<Self>) -> Div {
        let mode = segmented(
            "mcp-try-mode",
            vec![("Form".into(), !panel.raw_mode), ("Raw JSON".into(), panel.raw_mode)],
            |this: &mut Self, index, _, cx| {
                if let Some(panel) = this.try_mut() {
                    panel.raw_mode = index == 1;
                    cx.notify();
                }
            },
            cx,
        );
        let form: Vec<Div> = if panel.raw_mode {
            vec![area_input(&panel.raw, cx)]
        } else if panel.fields.is_empty() {
            vec![caption("This tool takes no arguments.", cx)]
        } else {
            panel.fields.iter().zip(&panel.inputs).enumerate().map(|(i, (f, input))| self.field_row(i, f, input, cx)).collect()
        };
        let result = panel.result.as_ref().map(|(text, ok, millis)| {
            let total = text.lines().count();
            let lines = text.lines().take(MAX_SHOWN_LINES).map(|line| div().child(line.chars().take(MAX_LINE_CHARS).collect::<String>()));
            let copy = text.clone();
            v_flex()
                .gap(space::SM)
                .child(
                    h_flex()
                        .gap(space::MD)
                        .items_center()
                        .child(status_line(format!("{} · {millis} ms", if *ok { "Result" } else { "Error" }), *ok, cx))
                        .child(ui_button("mcp-try-copy", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).child(button_icon("copy", icon::SM)).child("Copy result").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))),
                )
                .child(code_block(cx).children(lines))
                .when(total > MAX_SHOWN_LINES, |d| d.child(caption(format!("{} more lines; use Copy result.", total - MAX_SHOWN_LINES), cx)))
        });
        let back = back_row("mcp-try-back", panel.tool.name.clone(), cx, |this: &mut Self, _, cx| this.go(Place::Server, cx));
        v_flex()
            .w_full()
            .gap(space::LG)
            .child(back)
            .child(caption(format!("{} · runs as you, also when the tool is off for the AI", panel.server), cx))
            .child(mode)
            .children(form)
            .child(
                h_flex().child(
                    ui_button("mcp-try-run", ButtonVariant::Primary, ButtonSize::Md, false, panel.running.is_some(), cx)
                        .child(button_icon("send", icon::MD))
                        .child(if panel.running.is_some() { "Running…" } else { "Call tool" })
                        .on_click(cx.listener(|this, _, _, cx| this.run_tool(cx))),
                ),
            )
            .children(result)
    }
}
