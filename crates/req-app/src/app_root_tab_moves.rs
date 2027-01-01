//! Moving a request tab to another panel, or into a new one: from the menu of the tab, by dragging it, or with "Move
//! tab to the next panel". Only the user does this, and only within one project: what is typed, what waits for a yes, and
//! cookies belong to it.

use crate::app_root::AppRoot;
use crate::app_root_panel_split_and_close::{NO_ROOM, NewPlace};
use crate::open_projects::label_of;
use crate::ui::ui_toast::{self, Toast};
use crate::workbench::{OtherPanel, TabMove, Workbench};
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;

#[derive(Clone, Copy)]
pub(crate) enum TabDestination {
    /// `index`: the place in its strip.
    Panel { id: EditorPanelId, index: usize },
    New(NewPlace),
}

/// "shop · dev".
pub(crate) fn panel_caption(project: &str, environment: Option<&str>) -> String {
    environment.map_or_else(|| project.to_string(), |environment| format!("{project} · {environment}"))
}

impl AppRoot {
    fn workbench_in(&self, id: EditorPanelId) -> Option<Entity<Workbench>> {
        self.panels.get(id).map(|panel| panel.workbench.clone())
    }

    /// Panel `id`, when it closes because this one tab is all it has.
    pub(crate) fn leaves_with_its_tab(&self, id: EditorPanelId, cx: &App) -> Option<EditorPanelId> {
        self.panels.get(id).filter(|panel| panel.workbench.read(cx).tab_count() < 2).map(|_| id)
    }

    pub(crate) fn open_tab_menu(&mut self, from: EditorPanelId, tab: u64, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.workbench_in(from) else { return };
        let (project, collection) = (source.read(cx).project_key(), source.read(cx).tab(tab).and_then(|tab| tab.collection()));
        let others = self.panels.layout.order().into_iter().enumerate().filter(|(_, id)| *id != from).filter_map(|(index, id)| {
            let panel = self.panels.get(id)?.workbench.read(cx);
            let same_project = panel.project_key() == project;
            // What the request would be sent with there.
            let environment = match &collection {
                Some(collection) if same_project => Some(panel.selected_environment(collection).unwrap_or_else(|| "no environment".into())),
                None if same_project => None,
                _ => panel.shown_environment().map(String::from),
            };
            let caption = panel_caption(&label_of(&panel.project_key(), cx), environment.as_deref());
            Some(OtherPanel { id, label: format!("{} ({caption})", index + 1), same_project })
        });
        let others = others.collect();
        source.update(cx, |workbench, cx| workbench.open_tab_menu(tab, position, others, window, cx));
    }

    pub(crate) fn move_tab_as_chosen(&mut self, from: EditorPanelId, tab: u64, to: TabMove, window: &mut Window, cx: &mut Context<Self>) {
        let to = match to {
            TabMove::Split(axis) => TabDestination::New(NewPlace { beside: from, axis, before: false }),
            TabMove::Panel(id) => TabDestination::Panel { id, index: usize::MAX },
        };
        self.move_tab(from, tab, to, window, cx);
    }

    pub(crate) fn move_tab_to_next_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (from, workbench) = (self.panels.focused_id(), self.workbench().read(cx));
        let Some(tab) = workbench.active_tab().map(|tab| tab.id) else {
            return ui_toast::show(Toast::info("Only request tabs can be moved."), cx);
        };
        let project = workbench.project_key();
        let mut order = self.panels.layout.order();
        let at = order.iter().position(|id| *id == from).unwrap_or(0);
        order.rotate_left(at);
        let next = order.into_iter().skip(1).find(|id| self.panels.get(*id).is_some_and(|panel| panel.workbench.read(cx).project_key() == project));
        match next {
            Some(id) => self.move_tab(from, tab, TabDestination::Panel { id, index: usize::MAX }, window, cx),
            None => ui_toast::show(Toast::info("No other panel shows this project. Split this one first."), cx),
        }
    }

    pub(crate) fn move_tab(&mut self, from: EditorPanelId, tab: u64, to: TabDestination, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(why) = self.try_move_tab(from, tab, to, window, cx) {
            ui_toast::show(Toast::info(why), cx);
        }
    }

    /// `Err` = nothing has changed, and why.
    fn try_move_tab(&mut self, from: EditorPanelId, tab: u64, to: TabDestination, window: &mut Window, cx: &mut Context<Self>) -> Result<(), SharedString> {
        let Some(source) = self.workbench_in(from) else { return Ok(()) };
        source.read(cx).may_move(tab)?;
        let (id, index) = match to {
            TabDestination::Panel { id, .. } if id == from => return Ok(()),
            TabDestination::Panel { id, index } => {
                let Some(panel) = self.panels.get(id) else { return Ok(()) };
                let (project, panel) = (source.read(cx).project_key(), panel.workbench.read(cx));
                if panel.project_key() != project {
                    return Err(format!("This request belongs to project {}", label_of(&project, cx)).into());
                }
                if panel.has_modal() {
                    return Err("That panel waits for an answer first.".into());
                }
                (id, index)
            }
            TabDestination::New(place) => {
                let leaving = self.leaves_with_its_tab(from, cx);
                if leaving == Some(place.beside) {
                    // Moving its only tab would change nothing: the request is opened a second time, like with the button.
                    self.split_panel(from, place.axis, place.before, window, cx);
                    return Ok(());
                }
                if !self.can_split(place.beside, place.axis, leaving) {
                    return Err(NO_ROOM.into());
                }
                let Some(id) = self.open_new_panel(from, place, false, window, cx) else { return Ok(()) };
                (id, 0)
            }
        };
        let Some(target) = self.workbench_in(id) else { return Ok(()) };
        let moved = source.update(cx, |workbench, cx| workbench.take_tab(tab, cx))?;
        target.update(cx, |workbench, cx| workbench.put_tab(moved, index, window, cx));
        self.focus_panel(id, window, cx);
        // The new place first: ending in between leaves an unsaved edit twice and never not at all.
        let saved = target.update(cx, |workbench, cx| workbench.save_drafts(cx)).and_then(|()| source.update(cx, |workbench, cx| workbench.save_drafts(cx)));
        if let Err(err) = saved {
            ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        source.update(cx, |workbench, cx| workbench.tell_if_last(cx));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::panel_caption;

    #[test]
    fn a_panel_is_called_by_project_and_environment() {
        assert_eq!([panel_caption("shop", Some("dev")), panel_caption("shop", None)], ["shop · dev", "shop"]);
    }
}
