//! The filter bar above the table: callers (several), outcome or status class, collection,
//! method, free text and one collection run.

use crate::ui::ui_text_field::ui_search_field;
use super::MonitorView;
use super::monitor_format::{CALLERS, count};
use super::monitor_query::TableFilters;
use super::outcome_choice::OutcomeChoice;
use crate::design_tokens::{icon, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::toggle_button;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::request_model::HTTP_METHODS;
use req_core::workspace_store::Workspace;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FilterMenu {
    /// In the title row, on every tab.
    Project,
    Outcome,
    Collection,
    Method,
}

/// What a menu row sets.
#[derive(Clone)]
pub(super) enum Choice {
    Project(Option<Workspace>),
    Outcome(Option<OutcomeChoice>),
    Collection(Option<String>),
    Method(Option<String>),
}

impl MonitorView {
    fn choose(&mut self, choice: Choice, cx: &mut Context<Self>) {
        self.menu = None;
        match choice {
            Choice::Project(workspace) => return self.choose_project(workspace, cx),
            Choice::Outcome(value) => self.filters.outcome = value,
            Choice::Collection(value) => self.filters.collection = value,
            Choice::Method(value) => self.filters.method = value,
        }
        self.filters_changed(cx);
    }

    pub(super) fn dropdown(&self, menu: FilterMenu, id: &'static str, shown: String, set: bool, options: Vec<(String, Choice)>, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let trigger = ui_button(id, if set { ButtonVariant::Selected } else { ButtonVariant::Secondary }, ButtonSize::Sm, false, false, cx)
            .child(div().max_w(px(130.)).truncate().child(shown))
            .child(button_icon("chevron-down", icon::SM))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(menu);
                cx.notify();
            }));
        let holder = div().relative().flex_none().child(trigger);
        if self.menu != Some(menu) {
            return holder;
        }
        let rows = options.into_iter().enumerate().map(|(index, (label, choice))| {
            div()
                .id((id, index))
                .px(space::MD)
                .py(space::XS)
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(|s| s.bg(tk.fill_secondary))
                .whitespace_nowrap()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.choose(choice.clone(), cx)))
        });
        let list = v_flex()
            .id("monitor-filter-menu")
            .absolute()
            .top(px(28.))
            .left_0()
            .min_w(px(160.))
            .max_h(px(300.))
            .overflow_y_scroll()
            .p(space::XS)
            .occlude()
            .rounded(px(radius::MD))
            .border_1()
            .border_color(tk.border_strong)
            .bg(tk.surface_raised)
            .shadow_lg()
            .text_size(px(text_size::caption()))
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        holder.child(deferred(list).with_priority(10))
    }

    pub(super) fn render_filters(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let switch = self.render_table_switch(cx);
        let callers = CALLERS.into_iter().map(|(id, label)| {
            toggle_button(SharedString::from(format!("filter-caller-{id}")), label, self.filters.callers.contains(&id), cx).on_click(cx.listener(move |this, _, _, cx| {
                match this.filters.callers.iter().position(|c| *c == id) {
                    Some(at) => drop(this.filters.callers.remove(at)),
                    None => this.filters.callers.push(id),
                }
                this.filters_changed(cx);
            }))
        });
        let mut outcomes = vec![("All outcomes".to_string(), Choice::Outcome(None))];
        outcomes.extend(OutcomeChoice::ALL.into_iter().map(|o| (o.label(), Choice::Outcome(Some(o)))));
        let mut collections = vec![("All collections".to_string(), Choice::Collection(None))];
        collections.extend(self.collections.iter().map(|c| (c.clone(), Choice::Collection(Some(c.clone())))));
        let mut methods = vec![("All methods".to_string(), Choice::Method(None))];
        methods.extend(HTTP_METHODS.into_iter().map(|m| (m.to_string(), Choice::Method(Some(m.to_string())))));

        let outcome = self.filters.outcome;
        let collection = self.filters.collection.clone();
        let method = self.filters.method.clone();
        h_flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(space::SM)
            .child(switch)
            .children(callers)
            .child(self.dropdown(FilterMenu::Outcome, "filter-outcome", outcome.map_or("All outcomes".into(), OutcomeChoice::label), outcome.is_some(), outcomes, cx))
            .child(self.dropdown(FilterMenu::Collection, "filter-collection", collection.clone().unwrap_or_else(|| "All collections".into()), collection.is_some(), collections, cx))
            .child(self.dropdown(FilterMenu::Method, "filter-method", method.clone().unwrap_or_else(|| "All methods".into()), method.is_some(), methods, cx))
            .child(div().flex_1().min_w(px(150.)).child(ui_search_field(&self.search, ButtonSize::Sm, cx)))
            .children(self.filters.run_id.is_some().then(|| {
                ui_button("filter-run", ButtonVariant::Selected, ButtonSize::Sm, false, false, cx).child("One run").child(button_icon("close", icon::SM)).on_click(cx.listener(|this, _, _, cx| {
                    this.filters.run_id = None;
                    this.filters_changed(cx);
                }))
            }))
            .when(!self.filters.is_empty(), |d| {
                d.child(ui_button("filter-reset", ButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).child("Reset").on_click(cx.listener(|this, _, window, cx| {
                    this.filters = TableFilters::default();
                    this.search.update(cx, |input, cx| input.set_value("", window, cx));
                    this.filters_changed(cx);
                })))
            })
            .child(div().flex_none().text_size(px(text_size::caption())).text_color(tk.text_tertiary).child(format!("{} {}", count(self.data.total), if self.data.total == 1 { "row" } else { "rows" })))
    }
}
