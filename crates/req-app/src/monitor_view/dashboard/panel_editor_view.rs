//! Drawing the panel editor: the settings on the left, the response tree and the live preview on
//! the right.

use crate::ui::ui_text_field::ui_text_field;
use super::panel_editor::{EditorClosed, PanelEditor, PanelKind, Picker};
use crate::design_tokens::{control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::dashboard_panel_store::ChartKind;

const INTERVALS: [(Option<u32>, &str); 5] = [(None, "Manual"), (Some(1), "1 min"), (Some(5), "5 min"), (Some(15), "15 min"), (Some(60), "1 h")];

fn chart_name(chart: ChartKind) -> &'static str {
    match chart {
        ChartKind::Stat => "Stat",
        ChartKind::Bar => "Bar",
        ChartKind::Line => "Line",
        ChartKind::Table => "Table",
    }
}

pub(super) fn labelled(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    v_flex().flex_none().gap(space::XS).child(div().text_size(px(text_size::caption())).text_color(tokens(cx).text_secondary).child(label)).child(control)
}

pub(super) fn input_box(input: &Entity<InputState>, cx: &App) -> Div {
    div().child(ui_text_field(Input::new(input), ButtonSize::Md, cx))
}

impl PanelEditor {
    fn picker(&self, which: Picker, id: &'static str, shown: String, options: Vec<(String, Option<String>)>, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let trigger = ui_button(id, ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
            .w_full()
            .justify_between()
            .child(div().min_w_0().truncate().child(shown))
            .child(button_icon("chevron-down", icon::SM))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.picker = Some(which);
                cx.notify();
            }));
        let holder = div().relative().child(trigger);
        if self.picker != Some(which) {
            return holder;
        }
        let empty = options.is_empty().then(|| div().px(space::MD).py(space::XS).text_color(tk.text_tertiary).child("Save a request in a collection first."));
        let rows = options.into_iter().enumerate().map(|(index, (label, value))| {
            div().id((id, index)).px(space::MD).py(space::XS).cursor_pointer().hover(|s| s.bg(tk.fill_secondary)).truncate().child(label).on_click(cx.listener(move |this, _, _, cx| {
                match (which, value.clone()) {
                    (Picker::Request, Some(request)) => this.choose_request(request, cx),
                    (Picker::Environment, environment) => {
                        this.environment = environment;
                        this.load_stored(cx);
                    }
                    (Picker::Request, None) => {}
                }
                this.picker = None;
                cx.notify();
            }))
        });
        let list = v_flex()
            .id("panel-editor-picker")
            .absolute()
            .top(px(control::MD + 4.))
            .left_0()
            .w(px(280.))
            .max_h(px(220.))
            .overflow_y_scroll()
            .p(space::XS)
            .occlude()
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .children(empty)
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.picker = None;
                cx.notify();
            }));
        holder.child(deferred(list).with_priority(10))
    }

    fn render_form(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let requests = self.requests.iter().map(|r| (r.clone(), Some(r.clone()))).collect();
        let value = self.kind == PanelKind::Value;
        // A panel that sends does so without one; a value panel reads the sends of all of them.
        let none = if value { "Any environment" } else { "No environment" };
        let mut environments = vec![(none.to_string(), None)];
        environments.extend(self.environments.iter().map(|e| (e.clone(), Some(e.clone()))));
        let request = self.request.clone().unwrap_or_else(|| "Pick a saved request".into());
        let environment = self.environment.clone().unwrap_or_else(|| none.into());
        let charts = wrapping_segments(ChartKind::ALL.into_iter().map(|kind| {
            segment(SharedString::from(format!("panel-chart-{}", chart_name(kind))), chart_name(kind), self.chart == kind, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.chart = kind;
                cx.notify();
            }))
        }), cx);
        let custom = self.minutes.filter(|m| !INTERVALS.iter().any(|(v, _)| *v == Some(*m))).map(|m| (Some(m), format!("{m} min")));
        let intervals = wrapping_segments(INTERVALS.into_iter().map(|(v, l)| (v, l.to_string())).chain(custom).map(|(value, label)| {
            segment(SharedString::from(format!("panel-every-{label}")), label.clone(), self.minutes == value, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.minutes = value;
                cx.notify();
            }))
        }), cx);
        let kinds = wrapping_segments([(PanelKind::Refresh, "Own requests on a schedule"), (PanelKind::Value, "Value from response")].map(|(kind, label)| {
            segment(SharedString::from(format!("panel-kind-{label}")), label, self.kind == kind, cx).on_click(cx.listener(move |this, _, _, cx| this.set_kind(kind, cx)))
        }), cx);
        let about = if value { "One number of every logged response, whoever sent the request. Sends nothing by itself." } else { "The panel sends the request itself and draws the response." };
        let form = v_flex()
            .id("panel-editor-form")
            .flex_none()
            .w(relative(0.44))
            .h_full()
            .overflow_y_scroll()
            .gap(space::MD)
            .pr(space::XS)
            .child(labelled("Kind", kinds, cx).child(div().text_size(px(text_size::caption())).text_color(tokens(cx).text_tertiary).child(about)))
            .child(labelled("Title", input_box(&self.title, cx), cx))
            .child(labelled("Saved request", self.picker(Picker::Request, "panel-request", request, requests, cx), cx))
            .child(labelled("Environment", self.picker(Picker::Environment, "panel-environment", environment, environments, cx), cx));
        if value {
            return form.child(self.render_value_fields(cx));
        }
        let series = self.chart != ChartKind::Stat;
        form.child(labelled("Chart", charts, cx))
            .child(labelled("Refresh", intervals, cx))
            .when(series, |d| {
                d.child(labelled("Items (the record list)", input_box(&self.items, cx), cx))
                    .child(labelled("X (label inside a record)", input_box(&self.x, cx), cx))
                    .child(labelled("Y (number inside a record)", input_box(&self.y, cx), cx))
            })
            .when(!series || self.chart == ChartKind::Line, |d| {
                let label = if series { "Or one value, drawn over time" } else { "Value" };
                d.child(labelled(label, input_box(&self.value, cx), cx))
            })
    }
}

impl Render for PanelEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let title = if self.editing.is_some() { "Edit panel" } else { "Add panel" };
        let run_label = if self.running { "Running…" } else { "Run" };
        let footer = h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(
                ui_button("panel-run", ButtonVariant::Secondary, ButtonSize::Md, false, self.running || self.request.is_none(), cx)
                    .child(button_icon("play", icon::MD))
                    .child(run_label)
                    .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
            )
            .child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).text_color(tk.danger).children(self.error.clone()))
            .child(ui_button("panel-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(|_, _, _, cx| cx.emit(EditorClosed::Cancelled))))
            .child(ui_button("panel-save", ButtonVariant::Primary, ButtonSize::Md, false, false, cx).child(button_icon("check", icon::MD)).child("Save panel").on_click(cx.listener(|this, _, _, cx| this.save(cx))));
        let panel = modal_panel("panel-editor", ModalSize::Large, cx)
            .w(relative(0.98))
            .h(relative(0.98))
            .p(space::XXL)
            .gap(space::MD)
            .child(modal_title(title))
            .child(h_flex().flex_1().min_h_0().items_start().gap(space::LG).child(self.render_form(cx)).child(self.render_preview(cx)))
            .child(footer);
        // No click-outside close: a half-built panel would be lost.
        modal_layer("panel-editor-scrim", cx).child(panel)
    }
}
