//! The lower part of the log drawer: headers and body of the request or of the response.

use super::MonitorView;
use super::log_detail_drawer::{Drawer, DrawerTab};
use crate::design_tokens::{radius, space, text_size, tokens};
use gpui_kit::component::input::Editor;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_log_query::LogDetail;

impl MonitorView {
    pub(super) fn drawer_body(&self, drawer: &Drawer, detail: &LogDetail, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let caption = px(text_size::caption());
        let response = drawer.tab == DrawerTab::Response;
        let (headers, body, editor) = if response {
            (&detail.response_headers, &detail.response_body, &drawer.response_body)
        } else {
            (&detail.request_headers, &detail.request_body, &drawer.request_body)
        };
        let header_rows = headers.iter().map(|(name, value)| {
            h_flex()
                .items_start()
                .gap(space::MD)
                .py(space::XXS)
                .child(div().flex_none().w(px(130.)).truncate().font_weight(FontWeight::MEDIUM).child(name.clone()))
                .child(div().flex_1().min_w_0().text_color(tk.text_secondary).child(value.clone()))
        });
        let headers_block = if headers.is_empty() {
            div().text_size(caption).text_color(tk.text_tertiary).child("No headers.").into_any_element()
        } else {
            v_flex().id(if response { "drawer-response-headers" } else { "drawer-request-headers" }).flex_none().max_h(px(130.)).overflow_y_scroll().text_size(caption).children(header_rows).into_any_element()
        };
        let body_block = match body {
            Some(text) if !text.is_empty() => div().flex_1().min_h_0().rounded(px(radius::MD)).border_1().border_color(tk.border).child(Editor::new(editor).h_full().readonly(true).appearance(false)),
            _ => {
                let why = match (response, detail.row.status) {
                    (true, None) => "There was no response.",
                    _ => "No body was stored.",
                };
                div().flex_1().text_size(caption).text_color(tk.text_tertiary).child(why)
            }
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(space::SM)
            .child(headers_block)
            .when(detail.row.body_truncated, |d| d.child(div().flex_none().text_size(caption).text_color(tk.warning).child("Body truncated: only the first 256 KB are stored.")))
            .child(body_block)
    }
}
