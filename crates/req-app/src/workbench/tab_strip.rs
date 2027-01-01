//! The tab strip: method, name and dirty dot per request; drag to reorder or into another panel, middle click closes,
//! right click for the menu (`tab_menu`), double click keeps a preview tab.

use super::tree_panel::method_color;
use super::{PanelPlace, Workbench, WorkbenchEvent};
use crate::design_tokens::{DOT, TAB_BAR_H, radius, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, ui_icon_button};
use gpui_kit::component::h_flex;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::project_ref::ProjectKey;

/// GPUI gives a drag to everything that takes one: it says where it comes from.
#[derive(Clone)]
pub(crate) struct TabDrag {
    pub panel: EditorPanelId,
    pub project: ProjectKey,
    pub id: u64,
    title: SharedString,
}

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        div().px(space::LG).py(space::XS).rounded(px(radius::MD)).bg(tk.surface_raised).border_1().border_color(tk.accent_text).text_color(tk.text).child(self.title.clone())
    }
}

impl Workbench {
    /// The room of the panel. With another width the active tab may be out of sight.
    pub(crate) fn set_size(&mut self, size: (f32, f32)) {
        if self.size.0 != size.0 {
            self.scroll_to_active_tab();
        }
        self.size = size;
    }

    pub(super) fn scroll_to_active_tab(&self) {
        let index = self.tabs.iter().position(|t| Some(t.id) == self.active);
        let index = index.or_else(|| self.settings_tabs.iter().position(|t| Some(t.id) == self.active).map(|i| self.tabs.len() + i));
        if let Some(index) = index {
            self.tab_scroll.scroll_to_item(index);
        }
    }

    /// To the place of `onto`, or to the end.
    fn reorder_tab(&mut self, dragged: u64, onto: Option<u64>, cx: &mut Context<Self>) {
        let at = |id| self.tabs.iter().position(|t| t.id == id);
        let to = onto.map_or(self.tabs.len().checked_sub(1), at);
        let (Some(from), Some(to)) = (at(dragged), to) else { return };
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = Some(dragged);
        self.state_changed(cx);
    }

    /// `onto`: the tab under the pointer.
    fn drop_on_strip(&mut self, drag: &TabDrag, onto: Option<u64>, cx: &mut Context<Self>) {
        if drag.panel == self.panel_id() {
            return self.reorder_tab(drag.id, onto, cx);
        }
        let index = onto.and_then(|id| self.tabs.iter().position(|t| t.id == id)).unwrap_or(self.tabs.len());
        cx.emit(WorkbenchEvent::TabDropped { drag: drag.clone(), index });
    }

    /// On top of the active tab, in the accent colour while the panel has the focus.
    pub(super) fn active_tab_line(&self, cx: &App) -> Div {
        let tk = tokens(cx);
        div().absolute().top_0().left_0().right_0().h(px(2.)).bg(if self.place == PanelPlace::Other { tk.border_strong } else { tk.accent_text })
    }

    pub(super) fn render_tab_strip(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let (panel, project) = (self.panel_id(), self.project_key());
        // A tab of another project does not come in, so nothing lights up for it.
        let marked = |fill: Hsla| {
            let project = project.clone();
            move |style: StyleRefinement, drag: &TabDrag, _: &mut Window, _: &mut App| if drag.project == project { style.bg(fill) } else { style }
        };
        let tabs = self.tabs.iter().map(|tab| {
            let id = tab.id;
            let active = self.active == Some(id);
            let drag = TabDrag { panel, project: project.clone(), id, title: tab.title().into() };
            h_flex()
                .id(("request-tab", id as usize))
                .flex_none()
                .h_full()
                .max_w(px(220.))
                .items_center()
                .gap(space::SM)
                .pl(space::LG)
                .pr(space::SM)
                .relative()
                .border_r_1()
                .border_color(tk.border)
                .cursor_pointer()
                .when(active, |d| d.bg(tk.canvas).child(self.active_tab_line(cx)))
                .when(!active, |d| d.text_color(tk.text_secondary).hover(|s| s.bg(tk.hover)))
                .child(div().flex_none().text_size(px(text_size::micro())).font_weight(FontWeight::BOLD).text_color(method_color(&tab.method, cx)).child(tab.method.clone()))
                .child(div().min_w_0().truncate().when(tab.preview || tab.path.is_none(), |d| d.italic()).child(tab.title()))
                .when(tab.dirty, |d| d.child(div().flex_none().size(px(DOT)).rounded_full().bg(tk.warning)))
                .child(ui_icon_button(("request-tab-close", id as usize), "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.request_close_tab(id, cx);
                })))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.click_count() > 1 {
                        this.keep_tab(id, cx);
                    }
                    this.activate_tab(id, cx);
                }))
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.request_close_tab(id, cx);
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(WorkbenchEvent::OpenTabMenu { tab: id, position: event.position });
                }))
                .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .drag_over::<TabDrag>(marked(tk.selected))
                .on_drop(cx.listener(move |this, drag: &TabDrag, _, cx| this.drop_on_strip(drag, Some(id), cx)))
        });
        h_flex()
            .flex_none()
            .h(px(TAB_BAR_H))
            .items_end()
            .border_b_1()
            .border_color(tk.border)
            .bg(tk.surface)
            .drag_over::<TabDrag>(marked(tk.hover))
            .on_drop(cx.listener(|this, drag: &TabDrag, _, cx| this.drop_on_strip(drag, None, cx)))
            .child(h_flex().id("tab-strip-scroll").track_scroll(&self.tab_scroll).flex_1().min_w_0().h_full().items_end().overflow_x_scroll().children(tabs).children(self.render_settings_tab_buttons(cx)))
            .child(self.render_strip_buttons(cx))
            .children(self.tab_menu.as_ref().map(|(menu, _)| menu.clone()))
    }
}
