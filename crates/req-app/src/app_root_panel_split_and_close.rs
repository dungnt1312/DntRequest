//! Making a panel beside another one, closing one, and quitting, which asks every panel.

use crate::app_root::AppRoot;
use crate::app_root_workspaces::remember_project;
use crate::panel_area_fit;
use crate::saved_editor_panels::{SavedEditorPanel, mirror_focused, saved_panels_of};
use crate::ui::ui_toast::{self, Toast};
use crate::ui_prefs::UiPrefs;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::SplitAxis;
use req_core::request_model::RequestDoc;

pub(crate) const NO_ROOM: &str = "Not enough room for another panel. Make the window wider or hide the sidebar.";

/// Where a new panel goes: to the right of `beside` or below it; `before` = to the left or above.
#[derive(Clone, Copy)]
pub(crate) struct NewPlace {
    pub beside: EditorPanelId,
    pub axis: SplitAxis,
    pub before: bool,
}

/// A new panel with the project, environments and split of panel `like`; of its tabs only the saved request in front,
/// or none.
fn add_panel(prefs: &mut UiPrefs, like: EditorPanelId, place: NewPlace, with_request: bool) -> Option<SavedEditorPanel> {
    let mut saved = saved_panels_of(prefs);
    let mut panel = saved.get_mut(like)?.clone();
    panel.id = EditorPanelId(saved.next_id);
    if !with_request {
        panel.project.active_tab = None;
    }
    panel.project.open_tabs = panel.project.active_tab.iter().cloned().collect();
    let mut layout = saved.layout();
    if !layout.split(place.beside, panel.id, place.axis, place.before) {
        return None;
    }
    saved.next_id += 1;
    saved.layout = Some(layout);
    saved.panels.push(panel.clone());
    mirror_focused(prefs, saved);
    Some(panel)
}

/// Returns who gets the focus if `id` had it; `None` = the panel stays, being the only one. A project that no other
/// panel shows goes to the recent ones.
fn take_out(prefs: &mut UiPrefs, id: EditorPanelId) -> Option<EditorPanelId> {
    let mut saved = saved_panels_of(prefs);
    let mut layout = saved.layout();
    let heir = layout.remove(id)?;
    let shown_elsewhere = !saved.same_project(id).is_empty();
    let at = saved.panels.iter().position(|panel| panel.id == id)?;
    let gone = saved.panels.remove(at);
    saved.layout = Some(layout);
    if saved.focused == id {
        saved.focused = heir;
    }
    if !shown_elsewhere {
        remember_project(&mut prefs.recent_workspaces, gone.project);
    }
    mirror_focused(prefs, saved);
    Some(heir)
}

impl AppRoot {
    /// `leaving`: a panel that closes at the same time.
    pub(crate) fn can_split(&self, beside: EditorPanelId, axis: SplitAxis, leaving: Option<EditorPanelId>) -> bool {
        panel_area_fit::can_split(&self.panels.layout, beside, axis, leaving, self.panels.area)
    }

    /// The request in front is open in both panels then.
    pub(crate) fn split_panel(&mut self, id: EditorPanelId, axis: SplitAxis, before: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_split(id, axis, None) {
            return ui_toast::show(Toast::info(NO_ROOM), cx);
        }
        self.open_new_panel(id, NewPlace { beside: id, axis, before }, true, window, cx);
        self.workbench().clone().update(cx, |workbench, cx| {
            if workbench.is_empty() {
                workbench.open_draft(RequestDoc::new_inheriting(), window, cx);
            }
        });
    }

    /// Like panel `like`, and with the focus. The caller has checked the room.
    pub(crate) fn open_new_panel(&mut self, like: EditorPanelId, place: NewPlace, with_request: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<EditorPanelId> {
        self.remember_panel(like, cx);
        let saved = add_panel(&mut self.prefs, like, place, with_request)?;
        let layout = saved_panels_of(&self.prefs).layout();
        // Unsaved tabs that wait for somebody to open the project again are not for a panel that only looks beside.
        let panel = Self::open_panel(&saved, None, window, cx);
        self.panels.add(panel, layout);
        self.focus_panel(saved.id, window, cx);
        self.remember_environments(saved.id, cx);
        self.share_workspace_with_mcp(cx);
        Some(saved.id)
    }

    /// The command: with its tabs, unless one of them has something to lose.
    pub(crate) fn close_focused_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, workbench) = (self.panels.focused_id(), self.workbench().clone());
        if self.panels.len() < 2 {
            return ui_toast::show(Toast::info("This is the only panel."), cx);
        }
        if let Err(why) = workbench.read(cx).may_close_all(cx) {
            return ui_toast::show(Toast::info(why), cx);
        }
        if let Err(err) = self.ready_to_give_up(id, cx) {
            return ui_toast::show(Toast::info(format!("{err:#}")), cx);
        }
        workbench.update(cx, |workbench, cx| workbench.close_all_tabs(cx));
        self.close_panel(id, window, cx);
    }

    /// For a panel without tabs. Refused, with the reason, while something of its project still needs it.
    pub(crate) fn close_panel(&mut self, id: EditorPanelId, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.len() < 2 {
            return;
        }
        if let Err(err) = self.ready_to_give_up(id, cx) {
            return ui_toast::show(Toast::info(format!("{err:#}")), cx);
        }
        let Some(heir) = take_out(&mut self.prefs, id) else { return };
        self.save_prefs();
        let had_focus = self.panels.focused_id() == id;
        self.hand_over_closed_tabs(id, cx);
        self.panels.remove(id, heir, saved_panels_of(&self.prefs).layout());
        self.focus_moved(cx);
        if had_focus {
            let focus = self.workbench().read(cx).focus.clone();
            window.focus(&focus, cx);
        }
        self.share_workspace_with_mcp(cx);
    }

    /// "Reopen closed tab" goes on in another panel of the project.
    fn hand_over_closed_tabs(&self, id: EditorPanelId, cx: &mut Context<Self>) {
        let (Some(panel), Some(sibling)) = (self.panels.get(id), self.siblings(id, cx).into_iter().next()) else { return };
        let closed = panel.workbench.update(cx, |workbench, _| workbench.take_closed_tabs());
        sibling.update(cx, |workbench, _| workbench.add_closed_tabs(closed));
    }

    /// The window is closing: every panel after `after` has to agree. The first one with a question gets the focus and
    /// shows it; its yes (`WorkbenchEvent::QuitConfirmed`) goes on here.
    pub(crate) fn may_quit(&mut self, after: Option<EditorPanelId>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let order = self.panels.layout.order();
        let next = after.and_then(|after| order.iter().position(|id| *id == after)).map_or(0, |at| at + 1);
        for id in order.into_iter().skip(next) {
            let Some(workbench) = self.panels.get(id).map(|panel| panel.workbench.clone()) else { continue };
            if !workbench.update(cx, |workbench, cx| workbench.confirm_quit(cx)) {
                self.focus_panel(id, window, cx);
                return false;
            }
        }
        self.remember_window(window);
        self.cancel_update_download();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{NewPlace, add_panel, take_out};
    use crate::saved_editor_panels::{SavedEditorPanel, saved_panels_of};
    use crate::ui_prefs::UiPrefs;
    use req_core::editor_panel_id::EditorPanelId;
    use req_core::editor_panel_layout::SplitAxis;

    const ONE: EditorPanelId = EditorPanelId(1);
    const TWO: EditorPanelId = EditorPanelId(2);

    fn add_beside(prefs: &mut UiPrefs, id: EditorPanelId, axis: SplitAxis) -> Option<SavedEditorPanel> {
        add_panel(prefs, id, NewPlace { beside: id, axis, before: false }, true)
    }

    fn prefs() -> UiPrefs {
        let mut prefs = UiPrefs { workspace_dir: Some("C:\\work\\shop".into()), open_tabs: vec!["shop/a".into(), "shop/b".into()], active_tab: Some("shop/b".into()), side_by_side: true, ..Default::default() };
        prefs.environments.insert("shop".into(), "staging".into());
        prefs
    }

    #[test]
    fn a_new_panel_starts_with_the_request_in_front() {
        let mut prefs = prefs();
        let new = add_beside(&mut prefs, ONE, SplitAxis::Row).unwrap();
        assert_eq!((new.id, new.project.open_tabs.as_slice(), new.project.environments["shop"].as_str(), new.side_by_side), (TWO, ["shop/b".to_string()].as_slice(), "staging", true));
        let saved = saved_panels_of(&prefs);
        assert_eq!((saved.layout().order(), saved.focused, saved.next_id), (vec![ONE, TWO], ONE, 3));
        assert_eq!(prefs.open_tabs.len(), 2, "the first one keeps its tabs");
        // From a draft or a settings tab: nothing to show.
        saved_panels_of(&prefs);
        prefs.panels.as_mut().unwrap().panels[0].project.active_tab = None;
        let empty = add_beside(&mut prefs, ONE, SplitAxis::Column).unwrap();
        assert!(empty.project.open_tabs.is_empty() && empty.id == EditorPanelId(3));
        assert!(add_beside(&mut prefs, EditorPanelId(9), SplitAxis::Row).is_none());
    }

    /// A tab dropped on the left edge of a panel of another project.
    #[test]
    fn a_panel_for_a_moved_tab_has_the_project_of_the_tab() {
        let mut prefs = prefs();
        add_beside(&mut prefs, ONE, SplitAxis::Row).unwrap();
        let billing = &mut prefs.panels.as_mut().unwrap().panels[1].project;
        (billing.dir, billing.environments) = ("C:\\work\\billing".into(), Default::default());
        let new = add_panel(&mut prefs, ONE, NewPlace { beside: TWO, axis: SplitAxis::Row, before: true }, false).unwrap();
        assert_eq!((new.project.dir.as_str(), new.project.environments["shop"].as_str()), ("C:\\work\\shop", "staging"));
        assert!(new.project.open_tabs.is_empty() && new.project.active_tab.is_none(), "the tab comes by itself");
        assert_eq!(saved_panels_of(&prefs).layout().order(), [ONE, new.id, TWO]);
    }

    #[test]
    fn a_closed_panel_leaves_its_room_and_the_focus_to_its_neighbour() {
        let mut prefs = prefs();
        assert_eq!(take_out(&mut prefs, ONE), None, "the only one stays");
        add_beside(&mut prefs, ONE, SplitAxis::Row).unwrap();
        prefs.panels.as_mut().unwrap().focused = TWO;
        assert_eq!(take_out(&mut prefs, TWO), Some(ONE));
        let saved = saved_panels_of(&prefs);
        assert_eq!((saved.layout().order(), saved.focused, saved.next_id), (vec![ONE], ONE, 3), "an id is not used again");
        assert!(prefs.recent_workspaces.is_empty(), "the project is still open");

        // The last panel of a project: it can be found again under the recent ones.
        add_beside(&mut prefs, ONE, SplitAxis::Row).unwrap();
        prefs.panels.as_mut().unwrap().panels[1].project.dir = "C:\\work\\billing".into();
        assert_eq!(take_out(&mut prefs, EditorPanelId(3)), Some(ONE));
        assert_eq!((prefs.recent_workspaces.len(), prefs.recent_workspaces[0].dir.as_str()), (1, "C:\\work\\billing"));
        assert_eq!(prefs.workspace_dir.as_deref(), Some("C:\\work\\shop"));
    }
}
