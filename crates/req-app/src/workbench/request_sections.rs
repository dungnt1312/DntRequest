//! The section tabs of a request (Params, Headers, Auth, Body, Captures ..., with counts) and the
//! content of the chosen one. Tabs without room are in a menu at the end of the row.

use crate::design_tokens::space;
use super::request_tab::{AuthKind, BodyKind, RequestTab, Section};
use super::{TableKind, Workbench};
use crate::ui::ui_button::ButtonSize;
use crate::ui::ui_context_menu::{MenuItem, MenuPlace, open_menu};
use crate::ui::ui_layout::{underline_tab, underline_tab_strip};
use crate::ui::ui_tab_overflow::tabs_that_fit;
use crate::ui::ui_toolbar::menu_button;
use gpui_kit::component::v_flex;
use gpui_kit::*;

impl Workbench {
    fn pick_section(&mut self, id: u64, section: Section, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab_mut(id) {
            tab.section = section;
        }
        self.suggest = None;
        cx.notify();
    }

    pub(super) fn render_sections(&self, tab: &RequestTab, cx: &mut Context<Self>) -> Div {
        let id = tab.id;
        let count = |name: &str, n: usize| if n == 0 { name.to_string() } else { format!("{name} ({n})") };
        let marked = |name: &str, on: bool| if on { format!("{name} •") } else { name.to_string() };
        let labels = [
            (Section::Params, count(if tab.lacks_path_value(cx) { "Params !" } else { "Params" }, tab.params.to_pairs(cx).len() + tab.path_variables.rows.len())),
            (Section::Headers, count("Headers", tab.headers.to_pairs(cx).len())),
            (Section::Auth, marked("Auth", !matches!(tab.auth_kind, AuthKind::None | AuthKind::Inherit) || (tab.auth_kind == AuthKind::Inherit && self.vars.inherited.auth.is_some()))),
            (Section::Body, marked("Body", tab.body_kind != BodyKind::None)),
            (Section::Captures, count(if tab.capture_rules(cx).iter().any(|rule| tab.holds_back(rule)) { "Captures !" } else { "Captures" }, tab.capture_rules(cx).len())),
            (Section::Assertions, count("Assertions", tab.assertion_rules(cx).len())),
            (Section::Hooks, if tab.hook_pane.read(cx).needs_a_look() { "Hooks !".to_string() } else { count("Hooks", tab.hook_pane.read(cx).count()) }),
            (Section::Docs, marked("Docs", !tab.docs.read(cx).value().trim().is_empty())),
            (Section::Settings, if !tab.sending_settings(cx).verify_tls { "Settings ! TLS off".to_string() } else { marked("Settings", !tab.sending_settings(cx).is_default() || !tab.run_rules(cx).is_default()) }),
        ];
        // The chosen one stays, and one with a warning.
        let measured: Vec<_> = labels.iter().map(|(section, label)| (label.as_str(), tab.section == *section || label.contains('!'))).collect();
        let fits = tabs_that_fit(&measured, self.pane_widths().0 - 2. * f32::from(space::LG), cx);
        let (shown, hidden): (Vec<_>, Vec<_>) = labels.into_iter().zip(fits).partition(|(_, fits)| *fits);
        let more = (!hidden.is_empty()).then(|| {
            menu_button("section-more", "chevrons-right", "More sections", self.tab_menu.is_some(), ButtonSize::Sm, cx).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let workbench = cx.entity().downgrade();
                let items = hidden.iter().map(|&((section, ref label), _)| MenuItem::of(&workbench, label.clone(), move |this, _, cx| this.pick_section(id, section, cx)));
                open_menu(|this: &mut Self| &mut this.tab_menu, this, MenuPlace::ending_at(event.position()), items.collect(), window, cx);
            }))
        });
        let strip = underline_tab_strip(cx)
            .flex_nowrap()
            .items_center()
            .children(shown.into_iter().map(|((section, label), _)| {
                underline_tab(SharedString::from(format!("section-{section:?}")), label, tab.section == section, cx).on_click(cx.listener(move |this, _, _, cx| this.pick_section(id, section, cx)))
            }))
            .children(more);
        let content = match tab.section {
            Section::Params => self.render_kv_table(id, TableKind::Params, &tab.params, cx).children(self.render_path_variables(tab, cx)),
            Section::Headers => self.render_kv_table(id, TableKind::Headers, &tab.headers, cx).children(self.render_inherited_headers(tab, cx)),
            Section::Body => self.render_body_section(tab, cx),
            Section::Auth => self.render_auth_section(tab, cx),
            Section::Captures => self.render_captures_section(tab, cx),
            Section::Assertions => self.render_assertions_section(tab, cx),
            Section::Hooks => {
                let width = self.pane_widths().0 - 2. * f32::from(space::LG);
                tab.hook_pane.update(cx, |pane, cx| pane.set_width(width, cx));
                div().child(tab.hook_pane.clone())
            }
            Section::Docs => self.render_docs_section(tab, cx),
            Section::Settings => self.render_settings_section(tab, cx),
        };
        // Editors fill the section and scroll themselves; the other sections scroll here.
        let fills = tab.section == Section::Docs || (tab.section == Section::Body && matches!(tab.body_kind, BodyKind::Raw | BodyKind::Graphql));
        let holder = div().id("request-section").flex_1().min_h_0().pt(space::MD);
        v_flex().size_full().child(strip).child(if fills {
            holder.child(content)
        } else {
            // As wide as the panel: the drag handles of table rows are in its padding.
            holder.mx(-space::LG).px(space::LG).overflow_y_scroll().child(content)
        })
    }
}
