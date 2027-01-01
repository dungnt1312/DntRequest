//! The buttons at the right end of the tab strip: a new request, the request | response layout, and another panel
//! beside this one or below it.

use super::{Workbench, WorkbenchEvent};
use crate::app_commands::{CommandId, with_shortcut};
use crate::design_tokens::space;
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, ui_icon_button};
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use req_core::editor_panel_layout::SplitAxis;

impl Workbench {
    pub(super) fn render_strip_buttons(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, icon: &'static str, tip: String, cx: &App| {
            ui_icon_button(id, icon, IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        };
        let layout = if self.is_side_by_side() { "Stack request and response" } else { "Request and response side by side" };
        h_flex()
            .flex_none()
            .gap(space::XXS)
            .px(space::SM)
            .pb(space::XS)
            .child(
                button("request-tab-new", "plus", with_shortcut("New request", CommandId::NewRequest), cx)
                    .on_click(cx.listener(|this, _, window, cx| this.open_draft(req_core::request_model::RequestDoc::new_inheriting(), window, cx))),
            )
            .child(button("layout-toggle", "columns", with_shortcut(layout, CommandId::ToggleLayout), cx).on_click(cx.listener(|this, _, _, cx| this.toggle_layout(cx))))
            .child(button("panel-split-right", "split-right", with_shortcut("Split right", CommandId::SplitRight), cx).on_click(cx.listener(|_, _, _, cx| cx.emit(WorkbenchEvent::Split(SplitAxis::Row)))))
            .child(button("panel-split-down", "split-down", with_shortcut("Split down", CommandId::SplitDown), cx).on_click(cx.listener(|_, _, _, cx| cx.emit(WorkbenchEvent::Split(SplitAxis::Column)))))
    }
}
