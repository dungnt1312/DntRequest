//! The chart card of the Overview: requests per bucket, or how long they took (average, p50, p95
//! and p99 of the same buckets). Both follow the range and the filters.

use super::monitor_format::duration;
use super::requests_chart::{CHART_H, bucket_time, legend, requests_chart, time_label};
use super::{MonitorView, Range};
use crate::design_tokens::{space, text_size, tokens};
use crate::ui::ui_layout::{section_title, ui_card};
use crate::ui::ui_toolbar::{segment, segments};
use crate::ui::ui_line_chart::{Line, lines_chart};
use gpui_kit::component::h_flex;
use gpui_kit::*;
use req_core::request_log_latency::LatencyBucket;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    #[default]
    Requests,
    Latency,
}

type Pick = fn(&LatencyBucket) -> u64;

const LINES: [(&str, Pick); 4] = [("avg", |b| b.avg_ms), ("p50", |b| b.p50_ms), ("p95", |b| b.p95_ms), ("p99", |b| b.p99_ms)];

fn colors(cx: &App) -> [Hsla; 4] {
    let tk = tokens(cx);
    [tk.text_secondary, tk.success, tk.fb_blue, tk.method_put]
}

fn latency_chart(buckets: &[LatencyBucket], range: Range, cx: &App) -> Div {
    let lines = LINES.iter().zip(colors(cx)).map(|((_, pick), color)| Line { values: buckets.iter().map(|b| (b.count > 0).then(|| pick(b) as f64)).collect(), color });
    let tooltips = buckets.iter().map(|b| {
        let when = bucket_time(range, b.at_ms);
        if b.count == 0 {
            return format!("{when}: no requests").into();
        }
        let times: Vec<String> = LINES.iter().map(|(name, pick)| format!("{name} {}", duration(pick(b)))).collect();
        format!("{when}: {} ({} sent)", times.join(", "), b.count).into()
    });
    let label = |b: Option<&LatencyBucket>| b.map(|b| time_label(range, b.at_ms)).unwrap_or_default();
    // As high as the bars with their texts, so that switching moves nothing.
    div().w_full().h(px(CHART_H + 2. * (text_size::micro() + 6.))).child(lines_chart("latency-chart", (label(buckets.first()), label(buckets.last())), lines.collect(), tooltips.collect(), cx))
}

impl MonitorView {
    pub(super) fn render_chart_card(&self, cx: &mut Context<Self>) -> Div {
        let toggles = [(ChartKind::Requests, "Requests"), (ChartKind::Latency, "Latency")].map(|(kind, label)| {
            segment(SharedString::from(format!("monitor-chart-{label}")), label, self.chart == kind, cx).on_click(cx.listener(move |this, _, _, cx| {
                this.chart = kind;
                cx.notify();
            }))
        });
        let (title, legend, chart) = match self.chart {
            ChartKind::Requests => {
                let (legend, chart) = requests_chart(&self.data.buckets, self.range, cx);
                (self.range.chart_title(), legend, chart)
            }
            ChartKind::Latency => (self.range.latency_title(), legend(LINES.iter().map(|(name, _)| *name).zip(colors(cx)), cx), latency_chart(&self.data.latency, self.range, cx)),
        };
        ui_card(cx)
            .flex_1()
            .min_w_0()
            .gap(space::XS)
            .py(space::MD)
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(space::MD)
                    .child(section_title(title, None, cx))
                    .child(div().flex_1().child(legend))
                    .child(segments(cx).children(toggles)),
            )
            .child(chart)
    }
}
