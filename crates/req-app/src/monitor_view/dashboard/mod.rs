//! The Dashboards tab: a grid of panels, their "…" menu and the panel editor. Panels and their
//! points are read in the background and re-read while the tab is shown.

mod panel_card;
mod panel_chart;
mod panel_data;
mod panel_editor;
mod panel_editor_actions;
mod panel_editor_preview;
mod panel_editor_view;
mod panel_menu;
mod value_card;
mod value_confirmation;
mod value_form;

use super::monitor_range::Range;
use crate::design_tokens::{icon, space, tokens};
use crate::request_log_service::LogHandle;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_context_menu::ContextMenu;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use panel_editor::{EditorStart, PanelEditor};
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;
use std::time::Duration;

const TICK: Duration = Duration::from_secs(2);

pub struct DashboardView {
    log: LogHandle,
    /// What value panels show; the others keep their own history.
    range: Range,
    workspace: Option<Workspace>,
    cards: Vec<panel_data::CardData>,
    loaded: bool,
    loading: bool,
    /// Read once more after the running read.
    again: bool,
    error: Option<SharedString>,
    editor: Option<(Entity<PanelEditor>, Subscription)>,
    menu: Option<(Entity<ContextMenu>, Subscription)>,
    tick: Option<Task<()>>,
    _status: Subscription,
}

impl DashboardView {
    pub fn new(log: LogHandle, range: Range, cx: &mut Context<Self>) -> Self {
        let status = crate::schedule_service::status(cx);
        let _status = cx.observe(&status, |this, _, cx| {
            if this.tick.is_some() {
                this.reload(cx);
                cx.notify();
            }
        });
        Self { log, range, workspace: None, cards: Vec::new(), loaded: false, loading: false, again: false, error: None, editor: None, menu: None, tick: None, _status }
    }

    pub fn show(&mut self, workspace: Option<Workspace>, cx: &mut Context<Self>) {
        if self.workspace.as_ref().map(ProjectKey::of) != workspace.as_ref().map(ProjectKey::of) {
            // The editor would save its panel in the other project.
            (self.cards, self.loaded, self.error, self.editor, self.menu) = (Vec::new(), false, None, None, None);
            // A read under way is about the other project.
            self.again = self.loading;
        }
        self.workspace = workspace;
        self.reload(cx);
        cx.notify();
        self.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    pub fn set_range(&mut self, range: Range, cx: &mut Context<Self>) {
        self.range = range;
        if self.tick.is_some() {
            // A read under way still has the old range.
            self.again = self.loading;
            self.reload(cx);
        }
    }

    pub fn hide(&mut self) {
        self.tick = None;
        self.menu = None;
    }

    /// Esc: closes the editor; false when it was not open.
    pub fn close_top_layer(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.menu.take().is_some() || self.editor.take().is_some()
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        if std::mem::replace(&mut self.loading, true) {
            return;
        }
        let (log, range, project) = (self.log.clone(), self.range, ProjectKey::of(&ws));
        let task = cx.background_spawn(async move {
            let log = log.open()?;
            panel_data::load(&ws, &log, range).map_err(|err| format!("{err:#}"))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    _ if this.workspace.as_ref().map(ProjectKey::of) != Some(project) => {}
                    Ok(cards) => {
                        let changed = !this.loaded || this.error.is_some() || cards != this.cards;
                        this.cards = cards;
                        this.error = None;
                        this.loaded = true;
                        if changed {
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        this.error = Some(error.into());
                        this.loaded = true;
                        cx.notify();
                    }
                }
                if std::mem::take(&mut this.again) {
                    this.reload(cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for DashboardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        let states = self.workspace.as_ref().map(|ws| crate::schedule_service::states(ws, cx)).unwrap_or_default();
        let cards: Vec<AnyElement> = self.cards.iter().enumerate().map(|(index, card)| self.render_card(index, card, &states, cx)).collect();
        let hint = if self.workspace.is_none() {
            Some("Panels belong to a project. Choose one above.")
        } else if !self.loaded {
            Some("Loading…")
        } else if cards.is_empty() {
            Some("No panels yet. A panel charts numbers of a saved request's responses: of every send, or of its own on a schedule.")
        } else {
            None
        };
        let toolbar = h_flex()
            .flex_none()
            .items_center()
            .gap(space::MD)
            .child(div().flex_1().min_w_0().truncate().text_color(tk.text_secondary).child("The range is for panels of the kind Value from response. Others refresh while the app is open."))
            .children(self.workspace.is_some().then(|| {
                ui_button("panel-add", ButtonVariant::Primary, ButtonSize::Sm, false, false, cx)
                    .child(button_icon("plus", icon::SM))
                    .child("Add panel")
                    .on_click(cx.listener(|this, _, window, cx| this.open_editor(EditorStart::New, window, cx)))
            }));
        v_flex()
            .relative()
            .size_full()
            .child(
                v_flex()
                    .size_full()
                    .gap(space::MD)
                    .child(toolbar)
                    .children(self.error.clone().map(|e| div().flex_none().text_color(tk.danger).child(e)))
                    .children(hint.map(|text| div().py(space::XXL).text_color(tk.text_tertiary).child(text)))
                    .child(div().id("panel-grid").flex_1().min_h_0().overflow_y_scroll().child(h_flex().flex_wrap().items_start().gap(space::MD).children(cards))),
            )
            .children(self.menu.as_ref().map(|(menu, _)| menu.clone()))
            .children(self.editor.as_ref().map(|(editor, _)| editor.clone()))
    }
}
