//! The row of tabs over a response (Body, Headers, Cookies ...) with the controls of the shown tab at its right. It is
//! one row at every width: first the controls get compact, then the last tabs go into a menu. An open search field
//! stands between them, or below where there is no room.

use super::super::response_state::{MetaTab, ResponsePanel};
use super::hooks_tab::hooks_label;
use super::tests_tab::tests_label;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, control, space, text_size, tokens};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use crate::ui::ui_layout::{underline_tab, underline_tab_strip};
use crate::ui::ui_tab_overflow::{tabs_that_fit, tabs_width};
use crate::ui::ui_toolbar::menu_button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

/// The search field stands in the row when this much is free, and takes no more than that much.
const FIELD_MIN_W: f32 = 240.;
const FIELD_MAX_W: f32 = 360.;

/// The controls of one tab and the room they take.
#[derive(Default)]
pub(super) struct TabControls {
    items: Vec<AnyElement>,
    width: f32,
}

impl TabControls {
    pub(super) fn push(&mut self, item: impl IntoElement, width: f32) {
        self.width += width + f32::from(space::XS);
        self.items.push(item.into_any_element());
    }

    pub(super) fn push_icon(&mut self, item: impl IntoElement) {
        self.push(item, control::SM);
    }
}

impl ResponsePanel {
    fn meta_tabs(&self) -> Vec<(MetaTab, String)> {
        let Some(shown) = &self.shown else { return Vec::new() };
        let count = |label: &str, n: usize| if n == 0 { label.to_string() } else { format!("{label} ({n})") };
        let mut tabs = vec![
            (MetaTab::Body, "Body".to_string()),
            (MetaTab::Headers, count("Headers", shown.data.headers.len())),
            (MetaTab::Cookies, count("Cookies", shown.data.header_values("set-cookie").count())),
            (MetaTab::Timing, "Timing".to_string()),
        ];
        if !shown.record.tests.is_empty() || !shown.record.captures.is_empty() {
            tabs.push((MetaTab::Tests, tests_label(&shown.record.tests, self.width < EDITOR_PANEL_NARROW_W)));
        }
        if !shown.record.hooks.is_empty() {
            tabs.push((MetaTab::Hooks, hooks_label(&shown.record.hooks)));
        }
        if shown.echo.is_some() {
            tabs.push((MetaTab::Sent, "Sent".to_string()));
        }
        tabs
    }

    fn show_meta(&mut self, meta: MetaTab, cx: &mut Context<Self>) {
        self.meta = meta;
        cx.notify();
    }

    fn hidden_tabs_button(&self, hidden: Vec<(MetaTab, String)>, cx: &mut Context<Self>) -> Stateful<Div> {
        menu_button("response-more-tabs", "chevrons-right", "More tabs", self.menu.is_some(), ButtonSize::Sm, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            let panel = cx.entity().downgrade();
            let items = hidden.iter().map(|&(meta, ref label)| MenuItem::of(&panel, label.clone(), move |this, _, cx| this.show_meta(meta, cx)));
            open_menu(|this: &mut Self| &mut this.menu, this, MenuPlace::ending_at(event.position()), items.collect(), window, cx);
        }))
    }

    pub(super) fn render_tab_row(&self, cx: &mut Context<Self>) -> Div {
        let tabs = self.meta_tabs();
        let all = tabs_width(tabs.iter().map(|(_, label)| label.as_str()), cx);
        let mut controls = self.tab_controls(false, cx);
        if all + controls.width > self.width {
            controls = self.tab_controls(true, cx);
        }
        let room = self.width - controls.width;
        // The chosen one stays, and a failed test or hook is never out of sight.
        let failed = self.shown.as_ref().is_some_and(|shown| shown.record.tests.iter().any(|test| !test.passed));
        let labels: Vec<_> = tabs.iter().map(|(meta, label)| (label.as_str(), self.meta == *meta || (*meta == MetaTab::Tests && failed) || (*meta == MetaTab::Hooks && label.contains("failed")))).collect();
        let fits = tabs_that_fit(&labels, room, cx);
        let (shown, hidden): (Vec<_>, Vec<_>) = tabs.into_iter().zip(fits).partition(|(_, fits)| *fits);
        let hidden: Vec<_> = hidden.into_iter().map(|(tab, _)| tab).collect();
        let (field_beside, field_below) = if room - all >= FIELD_MIN_W { (self.render_search_row(cx), None) } else { (None, self.render_search_row(cx)) };
        let strip = underline_tab_strip(cx)
            .flex_nowrap()
            .items_center()
            .children(shown.into_iter().map(|((meta, label), _)| {
                underline_tab(SharedString::from(format!("response-meta-{meta:?}")), label, self.meta == meta, cx).on_click(cx.listener(move |this, _, _, cx| this.show_meta(meta, cx)))
            }))
            .children((!hidden.is_empty()).then(|| self.hidden_tabs_button(hidden, cx)))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .items_center()
                    .gap(space::XS)
                    .children(field_beside.map(|field| div().flex_1().min_w_0().max_w(px(FIELD_MAX_W)).child(field)))
                    .children(controls.items),
            );
        let error = self.filter_error().map(|error| div().text_size(px(text_size::caption())).text_color(tokens(cx).danger).child(error));
        v_flex().flex_none().gap(space::SM).child(strip).children(field_below).children(error)
    }
}
