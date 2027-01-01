//! The controls at the right of the response tabs: how the body is shown (Pretty / Raw / Tree, wrap, line numbers),
//! the search button, "copy all" of the headers and "reveal" of the sent request.

use super::super::response_state::{BodyView, MetaTab, ResponsePanel};
use super::headers_tab::copy_all_headers;
use super::tab_row::TabControls;
use crate::app_commands::{CommandId, with_shortcut};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use crate::ui::ui_toolbar::{choice_button, choice_button_width, segment, segments, segments_width, toolbar_button, toolbar_toggle};
use gpui_kit::*;
use req_core::response_body_analysis::BodyShape;

fn view_name(view: BodyView) -> &'static str {
    match view {
        BodyView::Pretty => "Pretty",
        BodyView::Raw => "Raw",
        BodyView::Tree => "Tree",
        BodyView::Preview => "Preview",
    }
}

impl ResponsePanel {
    pub(super) fn tab_controls(&self, compact: bool, cx: &mut Context<Self>) -> TabControls {
        let mut controls = TabControls::default();
        match self.meta {
            // The events of a stream have no other view.
            MetaTab::Body if self.stream.is_some() => {}
            MetaTab::Body => self.push_body_controls(&mut controls, compact, cx),
            MetaTab::Headers => {
                self.push_search_button(&mut controls, "Search headers".into(), cx);
                if let Some(data) = self.shown.as_ref().map(|shown| shown.data.clone()) {
                    controls.push_icon(toolbar_button("response-headers-json", "copy", "Copy all as JSON", ButtonSize::Sm, cx).on_click(move |_, _, cx| copy_all_headers(&data.headers, cx)));
                }
            }
            MetaTab::Sent => {
                let (icon, text) = if self.revealed { ("eye-off", "Hide secrets") } else { ("eye", "Reveal secrets (now shown as {{name}})") };
                controls.push_icon(toolbar_toggle("response-reveal", icon, self.revealed, text, cx).on_click(cx.listener(|this, _, _, cx| {
                    this.revealed = !this.revealed;
                    cx.notify();
                })));
            }
            MetaTab::Cookies | MetaTab::Timing | MetaTab::Tests | MetaTab::Hooks => {}
        }
        controls
    }

    /// Nothing while the field is open: it has its own close button.
    fn push_search_button(&self, controls: &mut TabControls, text: String, cx: &mut Context<Self>) {
        if self.search_input().is_some() && !self.search_shown(cx) {
            controls.push_icon(toolbar_button("response-search", "search", text, ButtonSize::Sm, cx).on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))));
        }
    }

    fn push_body_controls(&self, controls: &mut TabControls, compact: bool, cx: &mut Context<Self>) {
        let shape = self.analyzed().map(|body| body.shape);
        let views: Vec<_> = [BodyView::Pretty, BodyView::Raw, BodyView::Tree, BodyView::Preview]
            .into_iter()
            .filter(|view| match view {
                BodyView::Tree => shape == Some(BodyShape::Json),
                BodyView::Preview => matches!(shape, Some(BodyShape::Html | BodyShape::Svg | BodyShape::Image(_))),
                _ => true,
            })
            .collect();
        let lines = self.has_text() && matches!(self.view, BodyView::Pretty | BodyView::Raw);
        self.push_search_button(controls, with_shortcut("Filter: JSONPath or text", CommandId::FilterResponse), cx);
        if compact {
            let name = view_name(self.view);
            let width = choice_button_width(name, cx);
            let button = choice_button("response-view", name, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| this.open_view_menu(&views, lines, event.position(), window, cx)));
            return controls.push(button, width);
        }
        if lines {
            controls.push_icon(
                toolbar_toggle("response-wrap", "wrap", self.wrap, with_shortcut("Wrap lines", CommandId::ToggleWordWrap), cx).on_click(cx.listener(|this, _, window, cx| this.toggle_wrap(window, cx))),
            );
            controls.push_icon(
                toolbar_toggle("response-lines", "line-numbers", self.line_numbers, with_shortcut("Line numbers", CommandId::ToggleLineNumbers), cx)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_line_numbers(window, cx))),
            );
        }
        let width = segments_width(views.iter().map(|view| view_name(*view)), cx);
        let parts = views.into_iter().map(|view| {
            segment(SharedString::from(format!("response-view-{view:?}")), view_name(view), self.view == view, cx).on_click(cx.listener(move |this, _, window, cx| this.set_view(view, window, cx)))
        });
        controls.push(segments(cx).children(parts), width);
    }

    fn open_view_menu(&mut self, views: &[BodyView], lines: bool, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity().downgrade();
        let mut items: Vec<_> = views.iter().map(|&view| MenuItem::of(&panel, view_name(view), move |this, window, cx| this.set_view(view, window, cx)).checked(self.view == view)).collect();
        if lines {
            items.push(MenuItem::Separator);
            items.push(MenuItem::of(&panel, "Wrap lines", Self::toggle_wrap).checked(self.wrap).shortcut(CommandId::ToggleWordWrap));
            items.push(MenuItem::of(&panel, "Line numbers", Self::toggle_line_numbers).checked(self.line_numbers));
        }
        open_menu(|this: &mut Self| &mut this.menu, self, MenuPlace::ending_at(position), items, window, cx);
    }
}
