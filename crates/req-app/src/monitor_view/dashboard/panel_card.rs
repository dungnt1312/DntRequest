//! One panel of the grid: title, source request, last refresh, the chart, the "…" button and,
//! when the last run failed, why.

use super::super::approval_row::approval_row;
use super::DashboardView;
use super::panel_chart::panel_chart;
use super::panel_data::CardData;
use super::value_card::{step_label, value_chart, value_note};
use super::value_confirmation::waiting_chart;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, ui_icon_button};
use crate::ui::ui_layout::{section_title, time_ago, ui_card};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use req_core::dashboard_panel_store::Panel;
use req_core::schedule_runner::{JobId, JobState};
use std::collections::HashMap;

const CHART_H: f32 = 150.;

impl DashboardView {
    pub(super) fn render_card(&self, index: usize, card: &CardData, states: &HashMap<JobId, JobState>, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        let caption = px(text_size::caption());
        let state = states.get(&JobId::Panel(card.id.clone()));
        let (title, source, every) = match &card.panel {
            Ok(panel) => {
                let every = match (&panel.response_value, &card.values) {
                    (Some(rule), Some(Ok(series))) => format!("{} · {} per {}", rule.path, rule.aggregate.name(), step_label(series.step_ms)),
                    (Some(rule), _) => rule.path.clone(),
                    _ => panel.refresh_minutes.map_or("manual".to_string(), |m| format!("every {m} min")),
                };
                (panel.title.clone(), panel.request.clone(), every)
            }
            Err(_) => (card.id.name.clone(), card.id.key(), String::new()),
        };
        let refreshed = match (state, card.samples.last()) {
            (Some(state), _) if state.running => "refreshing…".to_string(),
            (_, Some((at, _, _))) => format!("updated {}", time_ago(*at)),
            _ => match state.and_then(|s| s.last_run_ms) {
                Some(at) => format!("failed {}", time_ago(at)),
                None => "never refreshed".to_string(),
            },
        };
        let values_error = card.values.as_ref().and_then(|v| v.as_ref().err().cloned());
        let error = card.panel.as_ref().err().cloned().or(values_error).or_else(|| state.and_then(|s| s.last_error.clone()));
        let approval = match (&card.panel, state.and_then(|s| s.needs_approval.as_deref()), &self.workspace) {
            (Ok(panel), Some(reason), Some(ws)) => panel.refresh_minutes.map(|every| approval_row(("panel-approve", index), ws.clone(), JobId::Panel(card.id.clone()), reason, every, panel.environment.as_deref(), cx)),
            _ => None,
        };
        let chart = match &card.panel {
            Ok(Panel { response_value: Some(rule), .. }) => match &card.values {
                Some(Ok(series)) if series.waiting => waiting_chart(cx),
                Some(Ok(series)) => value_chart(series, rule, self.range, cx),
                _ => div().into_any_element(),
            },
            Ok(panel) => {
                let points = card.samples.iter().map(|(at, x, y)| (if card.over_time { time_ago(*at) } else { x.clone() }, *y)).collect();
                panel_chart("panel-chart", &card.id.key(), panel.chart, points, cx)
            }
            Err(_) => div().into_any_element(),
        };
        let id = card.id.clone();
        let more = ui_icon_button(("panel-more", index), "more", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.open_menu(id.clone(), event.position(), window, cx)));
        ui_card(cx)
            .flex_1()
            .min_w(px(280.))
            .max_w(px(560.))
            .gap(space::XS)
            .py(space::MD)
            .overflow_hidden()
            .child(h_flex().flex_none().items_center().gap(space::MD).child(div().flex_1().min_w_0().overflow_hidden().child(section_title(title, None, cx))).child(more))
            .child(
                h_flex()
                    .flex_none()
                    .gap(space::MD)
                    .text_size(caption)
                    .text_color(tk.text_secondary)
                    .child(div().flex_1().min_w_0().truncate().child(source))
                    .child(div().flex_none().text_color(tk.text_tertiary).max_w(relative(0.6)).truncate().child(if card.values.is_some() { every } else { format!("{refreshed} · {every}") })),
            )
            .child(v_flex().flex_none().h(px(CHART_H)).pt(space::XS).child(chart))
            .children(card.values.as_ref().and_then(|v| v.as_ref().ok()).filter(|series| !series.waiting).map(|series| div().flex_none().text_size(caption).text_color(tk.text_tertiary).child(value_note(series, self.range))))
            .children(approval)
            .children(card.waiting.as_ref().map(|waiting| self.confirmation_row(index, waiting, cx)))
            .children(error.map(|e| div().id(("panel-error", index)).flex_none().max_h(px(48.)).overflow_y_scroll().text_size(caption).text_color(tk.danger).child(e)))
            .into_any_element()
    }
}
