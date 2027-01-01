//! The events of a streamed answer, newest first: while it runs, and after it ended. The chosen
//! one is shown in full below the list.

use super::super::Workbench;
use super::super::request_tab::ResponseState;
use super::super::response_state::ResponsePanel;
use super::{fmt_size, mono, note, row_height};
use crate::design_tokens::{icon, radius, space, tokens};
use crate::monitor_view::row_time;
use crate::ui::ui_badges::{Tone, ui_badge};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::app_paths::now_ms;
use req_core::event_stream_log::{MAX_KEPT_EVENTS, StreamEvent, StreamWatch};
use std::time::Duration;

/// How often the list of a running stream is drawn again: a fast stream must not keep the UI busy.
const REFRESH: Duration = Duration::from_millis(120);
/// Of a row's text; the whole of it is below the list.
const ROW_CHARS: usize = 400;

pub(crate) struct StreamPane {
    pub watch: StreamWatch,
    chosen: Option<StreamEvent>,
}

impl StreamPane {
    pub fn new(watch: StreamWatch) -> Self {
        Self { watch, chosen: None }
    }

    /// The answer has begun and is a stream.
    pub fn opened(&self) -> bool {
        self.watch.log().status.is_some()
    }
}

impl ResponsePanel {
    pub(super) fn render_stream(&self, pane: &StreamPane, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let count = pane.watch.log().events.len();
        let rows = uniform_list(
            "stream-events",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let tk = tokens(cx);
                let Some(pane) = &this.stream else { return Vec::new() };
                let log = pane.watch.log();
                let kept = log.events.len();
                range
                    .filter_map(|at| {
                        // Events may have been dropped since the list was laid out.
                        let event = log.events.get(kept.checked_sub(at + 1)?)?.clone();
                        let chosen = pane.chosen.as_ref() == Some(&event);
                        let text: String = event.data.chars().take(ROW_CHARS).map(|c| if c.is_control() { ' ' } else { c }).collect();
                        let text = if event.data.is_empty() && event.bytes > 0 { format!("({}, too long to show)", fmt_size(event.bytes)) } else { text };
                        Some(
                            h_flex()
                                .id(("stream-event", at))
                                .w_full()
                                .h(row_height())
                                .px(space::MD)
                                .gap(space::MD)
                                .cursor_pointer()
                                .when(chosen, |d| d.bg(tk.fill_secondary))
                                .child(div().flex_none().text_color(tk.text_tertiary).child(row_time(event.at_ms, now_ms())))
                                .children((!event.name.is_empty()).then(|| div().flex_none().w(px(90.)).truncate().text_color(tk.accent_text).child(event.name.clone())))
                                .child(div().flex_1().min_w_0().truncate().child(text))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(pane) = &mut this.stream {
                                        pane.chosen = Some(event.clone()).filter(|_| !chosen);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        let detail = pane.chosen.as_ref().map(|event| {
            let about = if event.id.is_empty() { fmt_size(event.bytes) } else { format!("id {} · {}", event.id, fmt_size(event.bytes)) };
            v_flex().flex_none().gap(space::XS).child(note(about, cx)).child(mono(div(), cx).id("stream-detail").max_h(px(160.)).overflow_y_scroll().p(space::MD).rounded(px(radius::MD)).bg(tk.fill_secondary).child(event.data.clone()))
        });
        let list = if count == 0 { div().p(space::LG).text_color(tk.text_tertiary).child("No event yet.").into_any_element() } else { rows.into_any_element() };
        v_flex().size_full().gap(space::SM).child(mono(div(), cx).flex_1().min_h_0().rounded(px(radius::MD)).border_1().border_color(tk.border).overflow_hidden().child(list)).children(detail)
    }

    /// `3 events · 1.2 KB`, and what is no longer kept.
    pub(super) fn stream_facts(&self) -> Option<String> {
        let log = self.stream.as_ref()?.watch.log();
        let dropped = log.total - log.events.len();
        let older = if dropped > 0 { format!(" · the last {} shown, at most {MAX_KEPT_EVENTS}", log.events.len()) } else { " · newest first".into() };
        Some(format!("{} event(s) · {}{older}", log.total, fmt_size(log.bytes)))
    }
}

impl Workbench {
    /// Draws a running stream again and again until its tab is no longer sending.
    pub(crate) fn follow_stream(&self, id: u64, generation: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut drawn = None;
            loop {
                cx.background_executor().timer(REFRESH).await;
                let going = this.update(cx, |this, cx| {
                    let Some(tab) = this.tab(id).filter(|t| t.send_generation == generation && matches!(t.response, ResponseState::Sending)) else { return false };
                    let now = tab.response_panel.read(cx).stream.as_ref().map(|pane| {
                        let log = pane.watch.log();
                        (log.status, log.total)
                    });
                    if now != drawn {
                        drawn = now;
                        tab.response_panel.update(cx, |_, cx| cx.notify());
                        cx.notify();
                    }
                    true
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The tab's answer while it streams; `None` before the server answered with one.
    pub(super) fn render_live_stream(&self, id: u64, panel: &Entity<ResponsePanel>, cx: &mut Context<Self>) -> Option<Div> {
        let facts = {
            let panel = panel.read(cx);
            panel.stream.as_ref().filter(|pane| pane.opened())?;
            panel.stream_facts().unwrap_or_default()
        };
        let stop = ui_button("stream-stop", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("stop", icon::SM)).child("Stop").on_click(cx.listener(move |this, _, _, cx| this.cancel_send(id, cx)));
        let bar = h_flex().flex_none().gap(space::MD).child(ui_badge("Live", Tone::Success, cx)).child(note(facts, cx).flex_1().min_w_0().truncate()).child(stop);
        Some(v_flex().size_full().gap(space::MD).child(bar).child(div().flex_1().min_h_0().child(panel.clone())))
    }
}
