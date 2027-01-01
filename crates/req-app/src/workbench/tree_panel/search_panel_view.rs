//! Drawing the workspace search: box, option buttons, hits grouped by request.

use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_text_field::ui_search_field;
use super::search_panel::{ResultRow, SearchPanel, Toggle};
use super::tree_history::method_color;
use crate::app_commands::{CommandId, with_shortcut};
use crate::design_tokens::{radius, space, text_size, tokens};
use crate::ui::ui_highlight::highlighted;
use crate::ui::ui_layout::toggle_button;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::workspace_search::{MAX_HITS, SearchField};

impl SearchPanel {
    fn option(&self, id: &'static str, label: &'static str, tip: &str, command: CommandId, on: bool, which: Toggle, cx: &mut Context<Self>) -> Stateful<Div> {
        let tip = with_shortcut(tip, command);
        toggle_button(id, label, on, cx).tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)).on_click(cx.listener(move |this, _, _, cx| this.toggle(which, cx)))
    }

    fn result_row(&self, at: usize, row: &ResultRow, cx: &mut Context<Self>) -> AnyElement {
        let tk = tokens(cx);
        match row {
            ResultRow::Request { path, method } => h_flex()
                .flex_none()
                .gap(space::SM)
                .px(space::SM)
                .pt(space::MD)
                .pb(space::XXS)
                .child(div().flex_none().text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(method, cx)).child(method.clone()))
                .child(div().flex_none().max_w(relative(0.6)).truncate().font_weight(FontWeight::MEDIUM).child(path.name().to_string()))
                .child(div().min_w_0().truncate().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(path.parent().map(|p| p.as_str().to_string()).unwrap_or_default()))
                .into_any_element(),
            ResultRow::Hit(index) => {
                let (index, hit) = (*index, &self.hits[*index]);
                let selected = index == self.selected;
                let label = match hit.field {
                    SearchField::Body | SearchField::Docs => format!("{} {}", hit.field.label(), hit.line),
                    field => field.label().to_string(),
                };
                h_flex()
                    .id(("search-hit", at))
                    .flex_none()
                    .gap(space::SM)
                    .px(space::SM)
                    .py(space::XXS)
                    .items_center()
                    .rounded(px(radius::MD))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(tk.selected))
                    .when(!selected, |d| d.hover(|s| s.bg(tk.hover)))
                    .child(div().flex_none().w(px(54.)).text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(label))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).child(highlighted(hit.snippet.clone(), &hit.ranges, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(index, cx)))
                    .into_any_element()
            }
        }
    }

    fn summary(&self) -> String {
        let requests = self.rows.iter().filter(|r| matches!(r, ResultRow::Request { .. })).count();
        if self.query.text.is_empty() {
            "Names, URLs, params, headers, auth, bodies and docs.".into()
        } else if self.searching {
            "Searching…".into()
        } else if self.hits.is_empty() {
            "No match.".into()
        } else if self.hits.len() >= MAX_HITS {
            format!("First {MAX_HITS} matches: narrow the search.")
        } else {
            format!("{} match(es) in {requests} request(s)", self.hits.len())
        }
    }
}

impl Render for SearchPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let options = h_flex()
            .flex_none()
            .gap(space::XS)
            .child(self.option("search-case", "Aa", "Match case", CommandId::SearchMatchCase, self.query.match_case, Toggle::Case, cx))
            .child(self.option("search-word", "Word", "Whole word", CommandId::SearchWholeWord, self.query.whole_word, Toggle::Word, cx))
            .child(self.option("search-regex", ".*", "Regular expression", CommandId::SearchRegex, self.query.regex, Toggle::Regex, cx));
        let status = match &self.error {
            Some(error) => div().text_color(tk.danger).child(error.clone()),
            None => div().text_color(tk.text_tertiary).child(self.summary()),
        };
        let rows: Vec<AnyElement> = self.rows.iter().enumerate().map(|(at, row)| self.result_row(at, row, cx)).collect();
        let panel = v_flex()
            .id("workspace-search")
            .size_full()
            .child(
                v_flex()
                    .flex_none()
                    .p(space::SM)
                    .gap(space::SM)
                    .child(div().child(ui_search_field(&self.input, ButtonSize::Sm, cx)))
                    .child(options)
                    .child(status.text_size(px(text_size::caption()))),
            )
            .child(v_flex().id("search-results").track_scroll(&self.scroll).flex_1().min_h_0().overflow_y_scroll().px(space::SM).pb(space::SM).children(rows));
        self.keys(panel, cx)
    }
}
