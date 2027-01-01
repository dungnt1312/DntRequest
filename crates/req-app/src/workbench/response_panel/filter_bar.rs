//! The search field of the Body and the Headers tab: closed it is an icon (`view_controls`), open it stands in or
//! below the row of tabs until Esc or its close button. The body filter runs on the background executor after a
//! short pause in typing.

use super::super::response_state::{BodyView, MetaTab, ResponsePanel};
use super::note;
use crate::design_tokens::space;
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_search_field;
use crate::ui::ui_toolbar::toolbar_button;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Escape, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::response_body_analysis::BodyShape;
use req_core::response_filter::{Filtered, filter_response};
use std::sync::Arc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(80);

impl ResponsePanel {
    pub(crate) fn filter_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_generation += 1;
        let generation = self.filter_generation;
        let query = self.filter.read(cx).value().to_string();
        let Some(body) = self.analyzed() else { return };
        if query.trim().is_empty() {
            return self.apply_filter(None, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            // Typing went on: don't start work that would be thrown away.
            if !this.read_with(cx, |this, _| this.filter_generation == generation).unwrap_or(false) {
                return;
            }
            let result = cx.background_spawn(async move { filter_response(&query, &body.pretty, body.json.as_deref()) }).await;
            this.update_in(cx, |this, window, cx| {
                if this.filter_generation == generation {
                    let result = result.map(|found| found.map(Arc::new)).transpose();
                    this.apply_filter(result, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Shows a finished filter (`None` = no filter) in the current view.
    fn apply_filter(&mut self, filtered: Option<Result<Arc<Filtered>, String>>, window: &mut Window, cx: &mut Context<Self>) {
        self.filtered = filtered;
        // Row numbers of the previous tree mean nothing in the new one.
        self.tree.expanded = match &self.filtered {
            Some(Ok(found)) => found.tree.as_ref().map(|tree| tree.expand_all().0),
            _ => None,
        }
        .or_else(|| self.tree.tree.as_ref().map(|tree| tree.expanded_to(2)))
        .unwrap_or_default();
        self.refresh_body(window, cx);
    }

    pub(crate) fn set_view(&mut self, view: BodyView, window: &mut Window, cx: &mut Context<Self>) {
        self.view = view;
        self.refresh_body(window, cx);
    }

    pub(super) fn has_text(&self) -> bool {
        matches!(self.analyzed().map(|body| body.shape), Some(BodyShape::Json | BodyShape::Text | BodyShape::Html | BodyShape::Svg))
    }

    /// What the shown tab can be searched with.
    pub(super) fn search_input(&self) -> Option<&Entity<InputState>> {
        match self.meta {
            MetaTab::Body if self.stream.is_none() && self.has_text() && matches!(self.view, BodyView::Pretty | BodyView::Tree) => Some(&self.filter),
            MetaTab::Headers => Some(&self.header_filter),
            _ => None,
        }
    }

    /// A filter in effect is never hidden.
    pub(super) fn search_shown(&self, cx: &App) -> bool {
        self.search_input().is_some_and(|input| self.search_open || !input.read(cx).value().is_empty())
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.search_input().cloned() else { return };
        self.search_open = true;
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        if let Some(input) = self.search_input().cloned() {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if self.meta == MetaTab::Body {
            self.filter_changed(window, cx);
        }
        // The keyboard stays in this panel.
        if let Some(workbench) = self.workbench.upgrade() {
            window.focus(&workbench.read(cx).focus.clone(), cx);
        }
        cx.notify();
    }

    /// Why the filter of the shown body cannot be used.
    pub(super) fn filter_error(&self) -> Option<String> {
        let filtered = self.filtered.as_ref().filter(|_| self.meta == MetaTab::Body && self.search_input().is_some())?;
        filtered.as_ref().err().cloned()
    }

    pub(super) fn render_search_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let input = self.search_input().filter(|_| self.search_shown(cx))?;
        let found = match (self.meta, &self.filtered) {
            (MetaTab::Headers, _) => Some(self.header_count(cx)),
            (_, Some(Ok(found))) => Some(format!("{} match{}", found.matches, if found.matches == 1 { "" } else { "es" })),
            _ => None,
        };
        let field = ui_search_field(input, ButtonSize::Sm, cx).when_some(found, |field, found| field.suffix(note(found, cx).flex_none()));
        // A JSONPath with one match may be a number worth following.
        let one = self.meta == MetaTab::Body && matches!(&self.filtered, Some(Ok(found)) if found.tree.is_some() && found.matches == 1);
        let chart = one.then(|| {
            toolbar_button("response-chart-value", "chart", "Chart this value…", ButtonSize::Sm, cx).on_click(cx.listener(|this, _, _, cx| {
                let path = this.filter.read(cx).value().trim().to_string();
                this.chart_value(path, cx);
            }))
        });
        let close = toolbar_button("response-search-close", "close", "Clear and close (Esc)", ButtonSize::Sm, cx).on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx)));
        let row = h_flex().flex_none().items_center().gap(space::XS).child(div().flex_1().min_w_0().child(field)).children(chart).child(close);
        Some(row.capture_action(cx.listener(|this, _: &Escape, window, cx| {
            cx.stop_propagation();
            this.close_search(window, cx);
        })))
    }
}
