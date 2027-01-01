//! The bar under the tabs of a panel: its project, where the shown tab lies in it, and the environment its
//! requests use.

use super::{Workbench, WorkbenchEvent};
use crate::design_tokens::{CONTEXT_BAR_H, space, text_size, tokens};
use crate::open_projects::project_name;
use crate::panel_area_fit::ContextBarFit;
use crate::project_picker_menu::project_tip;
use crate::ui::ui_picker_chip::ui_picker_chip;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl Workbench {
    /// "collection / folder / request" of the tab in front.
    fn breadcrumb(&self) -> String {
        if let Some(tab) = self.active_settings_tab() {
            let place = tab.folder().map(|folder| folder.parts().collect::<Vec<_>>().join(" / ")).unwrap_or_default();
            return format!("{place} / {}", tab.kind_name());
        }
        match self.active_tab().map(|tab| &tab.path) {
            Some(Some(path)) => path.parts().collect::<Vec<_>>().join(" / "),
            Some(None) => "Not saved yet".to_string(),
            None => String::new(),
        }
    }

    pub(super) fn render_context_bar(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let dir = self.dir.clone();
        let fit = ContextBarFit::new(self.size.0, self.shows_production(), text_size::font_scale());
        let project = ui_picker_chip("panel-project", "folder", project_name(&dir), None, cx)
            .max_w(px(fit.project_w))
            .when(!self.project_menu_open, |d| d.tooltip(move |window, cx| Tooltip::new(project_tip(&dir)).build(window, cx)))
            .on_click(cx.listener(|_, event: &ClickEvent, _, cx| cx.emit(WorkbenchEvent::ChooseProject(event.position()))));
        h_flex()
            .flex_none()
            .w_full()
            .h(px(CONTEXT_BAR_H))
            .px(space::MD)
            .gap(space::MD)
            .items_center()
            .border_b_1()
            .border_color(tk.border)
            .child(project)
            .child(div().flex_1().min_w_0().truncate().text_size(px(text_size::caption())).text_color(tk.text_secondary).children(fit.breadcrumb.then(|| self.breadcrumb())))
            .child(self.render_environment_picker(fit.environment_w, cx))
    }
}