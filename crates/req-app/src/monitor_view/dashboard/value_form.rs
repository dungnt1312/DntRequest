//! The "Value from response" half of the panel editor: source, path, aggregation, bucket and unit,
//! and the preview against the newest stored response of the request (or the one "Run" got).

use super::panel_editor::{Loaded, PanelEditor, PanelKind};
use super::panel_editor_view::{input_box, labelled};
use super::value_card::step_label;
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_chart::number;
use crate::ui::ui_layout::time_ago;
use crate::ui::ui_toolbar::{segment, wrapping_segments};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::project_ref::ProjectKey;
use req_core::response_value_rule::{Aggregate, ValueRule, ValueSource, preview};
use req_core::response_value_series::latest_stored_answer;
use req_core::trusted_collection_store::{CaptureMode, TrustedCollection};

const BUCKETS: [Option<u32>; 6] = [None, Some(5), Some(15), Some(60), Some(360), Some(1440)];

/// `(name, value)`: buttons of which one is chosen.
fn choices<T: Copy + PartialEq + 'static>(id: &'static str, options: Vec<(String, T)>, chosen: T, set: fn(&mut PanelEditor, T), cx: &mut Context<PanelEditor>) -> Div {
    wrapping_segments(options.into_iter().map(|(label, value)| {
        segment(SharedString::from(format!("{id}-{label}")), label.clone(), chosen == value, cx).on_click(cx.listener(move |this, _, _, cx| {
            set(this, value);
            cx.notify();
        }))
    }), cx)
}

impl PanelEditor {
    pub(super) fn value_rule(&self, cx: &App) -> ValueRule {
        let text = |input: &Entity<gpui_kit::component::input::InputState>| input.read(cx).value().trim().to_string();
        ValueRule { source: self.source, path: text(&self.path), aggregate: self.aggregate, bucket_minutes: self.bucket_minutes, unit: text(&self.unit) }
    }

    /// Shows the newest stored response of the chosen request; nothing is sent.
    pub(super) fn load_stored(&mut self, cx: &mut Context<Self>) {
        let (PanelKind::Value, Some(request)) = (self.kind, self.request.clone()) else { return };
        let (log, workspace, environment) = (self.log.clone(), self.workspace.clone(), self.environment.clone());
        let wanted = (request.clone(), environment.clone());
        let task = cx.background_spawn(async move {
            let log = log.open()?;
            log.flush();
            let Some(found) = latest_stored_answer(&log, &ProjectKey::of(&workspace), &request, environment.as_deref()).map_err(|e| format!("{e:#}"))? else {
                let collection = request.split('/').next().unwrap_or_default();
                let off = TrustedCollection::open(&workspace, collection).is_ok_and(|trusted| trusted.capture_mode() == CaptureMode::Off);
                return Err(if off {
                    "No stored response to preview: this collection's log keeps no bodies. Press Run to send the request once; the values are collected either way.".to_string()
                } else {
                    "No stored response to preview — send the request once.".to_string()
                });
            };
            Ok(Loaded { json: serde_json::from_str(&found.body).ok(), headers: found.headers, at_ms: Some(found.at_ms) })
        });
        cx.spawn(async move |this, cx| {
            let response = task.await;
            this.update(cx, |this, cx| {
                // Another request may have been picked, or "Run" pressed, meanwhile.
                if this.kind == PanelKind::Value && !this.running && (this.request.as_ref(), &this.environment) == (Some(&wanted.0), &wanted.1) {
                    this.response = Some(response);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_value_fields(&self, cx: &mut Context<Self>) -> Div {
        let sources = vec![("Body (JSONPath)".to_string(), ValueSource::Body), ("Header".to_string(), ValueSource::Header)];
        let aggregates = Aggregate::ALL.into_iter().map(|a| (a.name().to_string(), a)).collect();
        // One set by an agent or by hand is offered as well.
        let own = self.bucket_minutes.filter(|m| !BUCKETS.contains(&Some(*m))).map(Some);
        let buckets = BUCKETS.into_iter().chain(own).map(|b| (b.map_or("Follow the range".to_string(), |m| step_label(u64::from(m) * 60_000)), b)).collect();
        let path = if self.source == ValueSource::Body { "JSONPath of one number" } else { "Header name" };
        v_flex()
            .flex_none()
            .gap(space::MD)
            .child(labelled("Read from", choices("value-source", sources, self.source, |this, v| this.source = v, cx), cx))
            .child(labelled(path, input_box(&self.path, cx), cx))
            .child(labelled("Several values in one bucket", choices("value-aggregate", aggregates, self.aggregate, |this, v| this.aggregate = v, cx), cx))
            .child(labelled("Bucket size", choices("value-bucket", buckets, self.bucket_minutes, |this, v| this.bucket_minutes = v, cx), cx))
            .child(labelled("Unit (optional)", input_box(&self.unit, cx), cx))
    }

    /// The number the path finds, or why there is none.
    pub(super) fn render_value_preview(&self, cx: &App) -> AnyElement {
        let tk = tokens(cx);
        let caption = px(text_size::caption());
        let note = |text: String, color: Hsla| div().text_size(caption).text_color(color).child(text);
        let Some(Ok(loaded)) = &self.response else { return note("The number appears here once there is a response.".into(), tk.text_tertiary).into_any_element() };
        let rule = self.value_rule(cx);
        if rule.path.is_empty() {
            return note("Click a number above to use its path.".into(), tk.text_tertiary).into_any_element();
        }
        let from = loaded.at_ms.map_or("from this run".to_string(), |at| format!("from the response stored {}", time_ago(at)));
        match preview(&rule, &loaded.headers, loaded.json.as_ref()) {
            Err(error) => note(error, tk.danger).into_any_element(),
            Ok(value) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(div().text_size(px(text_size::scaled(36.))).line_height(relative(1.2)).font_weight(FontWeight::BOLD).text_color(tk.accent_text).child(format!("{} {}", number(value), rule.unit)))
                .child(note(from, tk.text_secondary))
                .into_any_element(),
        }
    }
}
