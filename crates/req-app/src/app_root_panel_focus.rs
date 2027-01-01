//! Which panel has the focus: the one the user pressed the mouse in last, or moved the keyboard into. The sidebar,
//! the header, the shortcuts and an empty chat are about it; what runs unattended never asks for it.

use crate::app_root::AppRoot;
use crate::saved_editor_panels::{mirror_focused, saved_panels_of};
use crate::workbench::PanelPlace;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;

impl AppRoot {
    /// The keyboard goes along when it is in another panel: what is typed must not end up beside the marked one.
    pub(crate) fn focus_panel(&mut self, id: EditorPanelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(own) = self.panels.get(id).map(|panel| panel.workbench.read(cx).focus.clone()) else { return };
        let elsewhere = self.panels.iter().any(|panel| panel.id != id && panel.workbench.read(cx).focus.contains_focused(window, cx));
        if elsewhere {
            window.focus(&own, cx);
        }
        if self.panels.focused_id() != id && self.panels.focus(id) {
            self.focus_moved(cx);
            self.share_panels_with_agents(cx);
        }
    }

    /// "Focus panel 1", 2, 3: as counted on the chips and in the menu of a tab, with the keyboard. Out of Monitor and
    /// Approvals too, like opening a request.
    pub(crate) fn go_to_panel(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open || self.overlay.is_some() || self.workbench().read(cx).has_modal() {
            return;
        }
        let Some(id) = self.panels.layout.order().get(index).copied() else { return };
        self.close_monitor(window, cx);
        self.close_approvals(window, cx);
        self.focus_panel(id, window, cx);
        let focus = self.workbench().read(cx).focus.clone();
        window.focus(&focus, cx);
    }

    /// Whichever panel shows this workbench.
    pub(crate) fn focus_workbench(&mut self, workbench: &Entity<crate::workbench::Workbench>, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.panels.iter().find(|panel| panel.workbench == *workbench).map(|panel| panel.id);
        if let Some(id) = found {
            self.focus_panel(id, window, cx);
        }
    }

    /// After another panel got the focus, or a panel came or went.
    pub(crate) fn focus_moved(&mut self, cx: &mut Context<Self>) {
        self.mark_panels(cx);
        let id = self.panels.focused_id();
        let mut saved = saved_panels_of(&self.prefs);
        saved.focused = id;
        mirror_focused(&mut self.prefs, saved);
        self.save_prefs();
        let (active, opens, workspace) = {
            let workbench = self.workbench().read(cx);
            (workbench.active, workbench.opens, workbench.workspace())
        };
        // What it opened while another one had the focus does not close Monitor or Approvals now.
        let panel = self.panels.focused_mut();
        (panel.seen_active_tab, panel.seen_opens) = (active, opens);
        self.quick_open.update(cx, |q, cx| q.refresh_if_stale(workspace, cx));
        cx.notify();
    }

    /// Tells each workbench how it is drawn: the only one, the focused one, or another.
    pub(crate) fn mark_panels(&self, cx: &mut Context<Self>) {
        let (only, focused) = (self.panels.len() == 1, self.panels.focused_id());
        for panel in self.panels.iter() {
            let place = match (only, panel.id == focused) {
                (true, _) => PanelPlace::Only,
                (_, true) => PanelPlace::Focused,
                _ => PanelPlace::Other,
            };
            panel.workbench.update(cx, |workbench, cx| workbench.set_place(place, cx));
        }
    }
}
