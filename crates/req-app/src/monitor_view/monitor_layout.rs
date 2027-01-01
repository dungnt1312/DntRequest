//! How the Monitor view is laid out: title row with the two tabs, the Overview cards and table
//! (stacked and scrolling when narrow) or the Dashboards tab, and the "Clear log" question.

use super::{COMPACT_W, MonitorTab, MonitorView, Range, kpi_tiles};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::underline_tab;
use crate::ui::ui_toolbar::{segment, segments};
use crate::ui::ui_modal::{ModalSize, modal_layer, modal_panel, modal_title};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl MonitorView {
    fn render_title_row(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let ranges: Vec<_> = Range::ALL.into_iter().map(|range| {
            segment(SharedString::from(format!("range-{}", range.key())), range.label(), self.range == range, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.set_range(range, cx)))
        })
            .collect();
        h_flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(space::MD)
            .child(div().flex_none().text_size(px(text_size::title())).line_height(px(text_size::scaled(26.))).font_weight(FontWeight::BOLD).mr(space::MD).child("Monitor"))
            .child(self.render_project_picker(cx))
            .children([(MonitorTab::Overview, "monitor-tab-overview", "Overview"), (MonitorTab::Dashboards, "monitor-tab-dashboards", "Dashboards"), (MonitorTab::AgentActivity, "monitor-tab-activity", "Agent activity")].map(|(tab, id, label)| {
                underline_tab(id, label, self.tab == tab, cx).on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
            }))
            .child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).text_color(tk.danger).children(self.error.clone()))
            .child(segments(cx).children(ranges).child(self.render_custom_range(cx)))
            .children((self.tab == MonitorTab::Overview).then(|| {
                h_flex()
                    .flex_none()
                    .gap(space::XS)
                    .child(ui_button("monitor-export", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("download", icon::SM)).child("Export").on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.open_export_menu(event.position(), window, cx))))
                    .child(ui_button("monitor-clear", ButtonVariant::Secondary, ButtonSize::Sm, false, false, cx).child(button_icon("trash", icon::SM)).child("Clear log").on_click(cx.listener(|this, _, _, cx| {
                        (this.confirm_clear, this.clear_activity) = (true, false);
                        cx.notify();
                    })))
            }))
    }

    fn render_clear_question(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let cancel = |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.confirm_clear = false;
            cx.notify();
        };
        let panel = modal_panel("clear-log-panel", ModalSize::Medium, cx)
            .max_w(px(460.))
            .p(space::XXL)
            .gap(space::LG)
            .child(modal_title("Clear the request log?"))
            .child(div().child("Every logged request of every project is deleted, whatever the range or filters, and with them the numbers value panels took from the responses. This can't be undone."))
            .child(Checkbox::new("clear-activity").label("Also clear agent activity").text_size(px(text_size::body())).checked(self.clear_activity).on_click(cx.listener(|this, on: &bool, _, cx| {
                this.clear_activity = *on;
                cx.notify();
            })))
            .child(
                h_flex()
                    .gap(space::MD)
                    .justify_end()
                    .child(ui_button("clear-cancel", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Cancel").on_click(cx.listener(cancel)))
                    .child(ui_button("clear-ok", ButtonVariant::Danger, ButtonSize::Md, false, false, cx).child(button_icon("trash", icon::MD)).child("Clear log").on_click(cx.listener(|this, _, _, cx| this.clear_log(cx)))),
            );
        modal_layer("clear-log-scrim", cx).on_click(cx.listener(cancel)).child(panel)
    }
}

impl Render for MonitorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        // A narrow centre (small window with the chat open) stacks the cards and scrolls.
        let compact = self.width < COMPACT_W;
        let title = self.render_title_row(cx);
        let width = self.width;
        let on_activity = self.tab == MonitorTab::AgentActivity;
        let activity_drawer = self.activity.update(cx, |view, cx| {
            view.width = width;
            view.render_drawer(cx).filter(|_| on_activity)
        });
        let content = v_flex().size_full().gap(space::MD).p(space::LG).child(title);
        let content = if self.tab == MonitorTab::Dashboards {
            content.child(div().flex_1().min_h_0().child(self.dashboards.clone())).into_any_element()
        } else if self.tab == MonitorTab::AgentActivity {
            content.child(div().flex_1().min_h_0().child(self.activity.clone())).into_any_element()
        } else {
            let tiles = kpi_tiles::kpi_tiles(&self.data.kpis, self.range, !self.filters.is_empty(), cx);
            let chart = self.render_chart_card(cx);
            let failing = self.render_top_failing(cx);
            let cards = if compact {
                v_flex().flex_none().gap(space::MD).child(chart.flex_none()).child(failing.w_full())
            } else {
                h_flex().flex_none().items_stretch().gap(space::MD).child(chart).child(failing)
            };
            let table = if self.by_request { self.render_latency_table(cx) } else { self.render_table(cx) };
            let body = v_flex()
                .gap(space::MD)
                .child(tiles)
                .child(cards)
                .children(self.render_checks(cx))
                .child(self.render_filters(cx));
            if compact {
                let table = v_flex().flex_none().h(px(260.)).child(table);
                content.child(div().id("monitor-compact").flex_1().min_h_0().overflow_y_scroll().child(body.child(table))).into_any_element()
            } else {
                content.child(body.flex_1().min_h_0().child(table)).into_any_element()
            }
        };
        v_flex()
            .id("monitor-view")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(tk.canvas)
            .child(content)
            .children(self.render_drawer(cx))
            .children(activity_drawer)
            .children(self.export_menu.as_ref().map(|(menu, _)| menu.clone()))
            .when(self.confirm_clear, |d| d.child(self.render_clear_question(cx)))
    }
}
