//! The URL bar (method, URL with variable chips, Send, Save, cURL, Ask AI) and the one-line preview of the URL that
//! will be sent. A narrow panel keeps Send as an icon and has the rest in a menu (`request_more_menu`).

use crate::ui::ui_popup::popup_below;
use crate::ui::ui_text_field::ui_text_field;
use super::request_tab::{RequestTab, ResponseState};
use super::tree_panel::method_color;
use super::{PanelPlace, Workbench, WorkbenchEvent};
use crate::ai_ready_gate::gate_ask_button;
use crate::app_commands::{CommandId, with_shortcut};
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, control, icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_toast::{self, Toast};
use crate::ui::ui_toolbar::{more_button, tip, toolbar_button, toolbar_icon};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_model::HTTP_METHODS;
use req_core::resolved_url_preview::preview_url;

impl Workbench {
    fn render_method(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let id = tab.id;
        let trigger = h_flex()
            .id("method-trigger")
            .h(px(control::MD))
            .w(px(96.))
            .px(space::MD)
            .gap(space::SM)
            .items_center()
            .justify_between()
            .rounded(px(radius::MD))
            .bg(tk.fill_secondary)
            .cursor_pointer()
            .hover(|s| s.bg(tk.fill_pressed))
            .child(div().font_weight(FontWeight::BOLD).text_color(method_color(&tab.method, cx)).child(tab.method.clone()))
            .child(div().text_color(tk.text_secondary).child(button_icon("chevron-down", icon::SM)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.method_menu_open = true;
                cx.notify();
            }));
        let holder = div().relative().flex_none().child(trigger);
        if !self.method_menu_open {
            return holder;
        }
        let rows = HTTP_METHODS.into_iter().map(|m| {
            h_flex()
                .id(SharedString::from(format!("method-{m}")))
                .px(space::MD)
                .py(space::XS)
                .rounded(px(radius::SM))
                .cursor_pointer()
                .when(tab.method == m, |d| d.bg(tk.fill_secondary))
                .hover(|s| s.bg(tk.hover))
                .font_weight(FontWeight::BOLD)
                .text_color(method_color(m, cx))
                .child(m)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.push_undo(id, cx);
                    if let Some(tab) = this.tab_mut(id) {
                        tab.method = m.to_string();
                    }
                    this.method_menu_open = false;
                    this.on_tab_edited(id, window, cx);
                }))
        });
        // "Out" is judged against the popup itself: on the trigger's holder a press on a row counted as outside.
        let menu = v_flex()
            .id("method-popup")
            .min_w(px(150.))
            .p(space::XS)
            .occlude()
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.method_menu_open = false;
                cx.notify();
            }));
        holder.child(popup_below(control::MD, false, menu))
    }

    pub(super) fn render_request_line(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let id = tab.id;
        let sending = matches!(tab.response, ResponseState::Sending);
        let narrow = self.size.0 < EDITOR_PANEL_NARROW_W;
        let pasted = cx.entity().downgrade();
        let url = self.var_input(&tab.url, cx).on_paste(move |item, window, cx| pasted.update(cx, |this, cx| this.paste_into_url(id, item, window, cx)).unwrap_or(false));
        // Of several panels, the one with the focus can be told by its URL field.
        let url = ui_text_field(url, ButtonSize::Md, cx);
        let url = match self.place {
            PanelPlace::Only => url,
            PanelPlace::Focused => url.border_color(tokens(cx).accent_text),
            PanelPlace::Other => url.border_color(tokens(cx).border_strong),
        };
        let line = h_flex()
            .gap(space::MD)
            .items_center()
            .child(self.render_method(tab, cx))
            .child(div().flex_1().min_w_0().child(url))
            .child(
                ui_button("request-send", ButtonVariant::Primary, ButtonSize::Md, narrow, sending, cx)
                    .map(|d| if sending { d.child(Spinner::new().with_size(px(14.))) } else { d.child(button_icon("send", icon::MD)) })
                    .when(!narrow, |d| d.child(if sending { "Sending" } else { "Send" }))
                    .tooltip(tip(with_shortcut("Send request", CommandId::SendRequest)))
                    .when(!sending, |d| d.on_click(cx.listener(move |this, _, window, cx| this.send_tab(id, window, cx)))),
            )
            .map(|line| if narrow { line.child(self.render_request_more(id, cx)) } else { line.children(self.render_request_buttons(tab, cx)) });
        v_flex().flex_none().gap(space::XS).child(line).children(self.render_url_preview(tab, cx))
    }

    fn render_request_more(&self, id: u64, cx: &mut Context<Self>) -> Stateful<Div> {
        more_button("request-more", self.tab_menu.is_some(), ButtonSize::Md, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.open_request_menu(id, event.position(), window, cx)))
    }

    fn render_request_buttons(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let id = tab.id;
        let button = |name: &'static str, icon: &'static str, text: String, cx: &App| toolbar_button(name, icon, text, ButtonSize::Md, cx);
        let save = ui_button("request-save", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx)
            .child(button_icon("check", icon::MD))
            .child("Save")
            .tooltip(tip(with_shortcut("Save request", CommandId::SaveRequest)))
            .on_click(cx.listener(move |this, _, window, cx| this.save_tab(id, window, cx)));
        let mut buttons = vec![
            save,
            button("request-curl", "copy", with_shortcut("Copy as cURL", CommandId::CopyAsCurl), cx).on_click(cx.listener(move |this, _, _, cx| this.copy_as_curl(id, cx))),
            button("request-code", "code", with_shortcut("Copy as code", CommandId::CopyAsCode), cx).on_click(cx.listener(|this, _, window, cx| this.open_copy_as_code(window, cx))),
        ];
        if let Some(path) = tab.path.clone().filter(|path| path.parent().is_some()) {
            let check = button("request-check", "clock", "Run every N minutes and check the status".into(), cx);
            buttons.push(check.on_click(cx.listener(move |this, _, window, cx| this.open_check_dialog(path.clone(), false, window, cx))));
        }
        if let Some(about) = Self::about_request(tab) {
            let ask = gate_ask_button(toolbar_icon("request-ask-ai", "chat", ButtonSize::Md, cx), "Ask AI about this request", self.workspace.as_ref(), cx);
            buttons.push(ask.on_click(cx.listener(move |_, _, _, cx| cx.emit(WorkbenchEvent::AskAi(about.clone())))));
        }
        buttons
    }

    /// Filled from non-secret variables only, so it is safe to show and to copy.
    fn render_url_preview(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Option<Div> {
        let tk = tokens(cx);
        let preview = preview_url(&self.vars.inherited.apply(&tab.to_doc(cx)), &self.vars.public());
        if preview.is_empty() {
            return None;
        }
        let text = format!("→ {} {preview}", tab.method);
        Some(
            h_flex()
                .gap(space::XS)
                .items_center()
                .pl(space::XXS)
                .text_size(px(text_size::caption()))
                .text_color(tk.text_tertiary)
                .child(div().min_w_0().truncate().child(text))
                .child(toolbar_button("url-preview-copy", "copy", "Copy this URL (secrets stay as names)", ButtonSize::Sm, cx).on_click(cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(preview.clone()));
                    ui_toast::show(Toast::success("URL copied"), cx);
                }))),
        )
    }
}
