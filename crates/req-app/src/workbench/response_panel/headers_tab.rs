//! Headers tab: the list, narrowed by the search field over it, and copying one header or all of them as JSON.

use super::super::response_state::ResponsePanel;
use crate::design_tokens::{space, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, ui_icon_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

fn copy(text: String, what: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    ui_toast::show(Toast::success(format!("{what} copied")), cx);
}

/// `[{"name": .., "value": ..}]`, repeated headers kept.
fn headers_json(headers: &[(String, String)]) -> String {
    let list: Vec<_> = headers.iter().map(|(name, value)| serde_json::json!({"name": name, "value": value})).collect();
    serde_json::to_string_pretty(&list).unwrap_or_default()
}

pub(super) fn copy_all_headers(headers: &[(String, String)], cx: &mut App) {
    copy(headers_json(headers), "Headers", cx);
}

/// One `name: value` row with its copy button.
pub(super) fn header_row<V: 'static>(id: &'static str, index: usize, name: &str, value: &str, cx: &mut Context<V>) -> Div {
    let tk = tokens(cx);
    let line = format!("{name}: {value}");
    h_flex()
        .items_start()
        .gap(space::MD)
        .py(space::XS)
        .border_b_1()
        .border_color(tk.divider)
        .child(div().flex_none().w(relative(0.4)).max_w(px(220.)).font_weight(FontWeight::MEDIUM).child(name.to_string()))
        .child(div().flex_1().min_w_0().text_color(tk.text_secondary).child(value.to_string()))
        .child(ui_icon_button((id, index), "copy", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(move |_, _, cx| copy(line.clone(), "Header", cx)))
}

impl ResponsePanel {
    /// The headers that match the search, with their place in the response.
    fn found_headers<'a>(&self, headers: &'a [(String, String)], cx: &App) -> Vec<(usize, &'a (String, String))> {
        let needle = self.header_filter.read(cx).value().trim().to_lowercase();
        headers.iter().enumerate().filter(|(_, (name, value))| needle.is_empty() || name.to_lowercase().contains(&needle) || value.to_lowercase().contains(&needle)).collect()
    }

    /// "2 of 14".
    pub(super) fn header_count(&self, cx: &App) -> String {
        let headers = self.shown.as_ref().map_or(&[][..], |shown| &shown.data.headers);
        format!("{} of {}", self.found_headers(headers, cx).len(), headers.len())
    }

    pub(super) fn render_headers(&self, cx: &mut Context<Self>) -> Div {
        let Some(data) = self.shown.as_ref().map(|s| s.data.clone()) else { return div() };
        let rows: Vec<_> = self.found_headers(&data.headers, cx).into_iter().map(|(i, (name, value))| header_row("response-header-copy", i, name, value, cx)).collect();
        v_flex().size_full().child(v_flex().id("response-headers").flex_1().min_h_0().overflow_y_scroll().pr(space::LG).children(rows))
    }
}
