//! The layers above the window (quick open / command palette, shortcuts cheat sheet) and the
//! commands that need both the root view and a panel: who has the keyboard before and after.

use crate::app_commands::{self, CommandId};
use crate::app_root::AppRoot;
use crate::cheat_sheet::CheatSheetEvent;
use crate::quick_open::{OpenContext, QuickOpenEvent};
use crate::workbench::TreePanel;
use gpui_kit::*;
use req_core::item_path::ItemPath;

/// Requests remembered as recently opened.
const RECENT_LIMIT: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Overlay {
    QuickOpen,
    CheatSheet,
}

impl AppRoot {
    /// False while something covers the tabs: their commands must not act unseen.
    pub(crate) fn tabs_reachable(&self, cx: &App) -> bool {
        !self.settings_open && !self.monitor_open && !self.approvals_open && self.overlay.is_none() && !self.has_profile_dialog() && !self.workbench().read(cx).has_modal()
    }

    fn show_overlay(&mut self, overlay: Overlay, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_none() {
            self.overlay_return = window.focused(cx);
        }
        self.overlay = Some(overlay);
        cx.notify();
    }

    pub(crate) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.take().is_some() {
            let back = self.overlay_return.take().unwrap_or_else(|| self.focus.clone());
            window.focus(&back, cx);
            cx.notify();
        }
    }

    /// Ctrl+K ("") / Ctrl+Shift+P (">") / Ctrl+E ("#"): the same overlay in different modes. The
    /// key of the mode already shown closes it.
    pub(crate) fn toggle_quick_open(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.workbench().read(cx).has_modal() {
            return;
        }
        if self.overlay == Some(Overlay::QuickOpen) && self.quick_open.read(cx).is_in_mode(prefix, cx) {
            return self.close_overlay(window, cx);
        }
        self.show_overlay(Overlay::QuickOpen, window, cx);
        let (environments, environment) = self.workbench().update(cx, |w, cx| w.environment_choices(cx));
        let context = OpenContext { workspace: self.workbench().read(cx).workspace(), recent: self.prefs.recent_requests.clone(), environments, environment };
        self.quick_open.update(cx, |q, cx| q.open(prefix, context, window, cx));
    }

    pub(crate) fn toggle_cheat_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Some(Overlay::CheatSheet) {
            return self.close_overlay(window, cx);
        }
        self.show_overlay(Overlay::CheatSheet, window, cx);
        self.cheat_sheet.update(cx, |sheet, cx| sheet.open(window, cx));
    }

    /// Esc: the overlay, else a dialog about a profile, else Settings, else the tree over the editor, else Monitor or Approvals, else the
    /// workbench's modal or menu.
    pub(crate) fn close_top_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        } else if self.has_profile_dialog() {
            self.close_profile_dialog(window, cx);
        } else if self.settings_open {
            if !self.settings.update(cx, |settings, cx| settings.take_back(window, cx)) {
                self.close_settings(window, cx);
            }
        } else if self.close_tree_drawer(cx) {
            // That was it.
        } else if self.monitor_open {
            if !self.monitor.update(cx, |monitor, cx| monitor.close_top_layer(cx)) {
                self.close_monitor(window, cx);
            }
        } else if self.approvals_open {
            self.close_approvals(window, cx);
        } else {
            self.workbench().update(cx, |w, cx| w.close_topmost_layer(cx));
        }
    }

    pub(crate) fn on_quick_open(&mut self, event: &QuickOpenEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A pick queued while results were pending arrives after Esc: ignored.
        if self.overlay != Some(Overlay::QuickOpen) {
            return;
        }
        self.close_overlay(window, cx);
        match event {
            QuickOpenEvent::Open { path, new_tab } => {
                self.close_settings_if_open(window, cx);
                self.open_path(path, *new_tab, window, cx);
            }
            // Dispatched from where the keyboard was, like its shortcut.
            QuickOpenEvent::Run(id) => window.dispatch_action(app_commands::command(*id).action(), cx),
            QuickOpenEvent::Environment(name) => self.workbench().update(cx, |w, cx| w.choose_environment(name.clone(), cx)),
        }
    }

    pub(crate) fn on_cheat_sheet(&mut self, _: &CheatSheetEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
    }

    fn open_path(&mut self, path: &ItemPath, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.workbench().update(cx, |w, cx| {
            if new_tab {
                w.open_request_in_new_tab(path, window, cx);
            } else {
                w.open_request(path, true, window, cx);
            }
        });
    }

    fn close_settings_if_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(window, cx);
        }
    }

    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(window, cx);
        } else {
            self.open_settings(crate::settings_view::SettingsSection::Appearance, window, cx);
        }
    }

    pub(crate) fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::ActiveTheme as _;
        if crate::design_tokens::THEME_SWITCH_ENABLED {
            let dark = cx.theme().mode.is_dark();
            self.set_dark(!dark, window, cx);
        }
    }

    /// Runs `run` on the tree panel, shown and holding the keyboard.
    pub(crate) fn with_tree(&mut self, window: &mut Window, cx: &mut Context<Self>, run: impl FnOnce(&mut TreePanel, &mut Window, &mut Context<TreePanel>)) {
        if !self.tabs_reachable(cx) {
            return;
        }
        self.show_sidebar(window, cx);
        let tree = self.workbench().read(cx).tree_panel();
        tree.update(cx, |tree, cx| run(tree, window, cx));
    }

    pub(crate) fn show_workspace_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
        self.with_tree(window, cx, |tree, window, cx| tree.show_search(window, cx));
    }

    pub(crate) fn focus_tree_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
        self.with_tree(window, cx, |tree, window, cx| tree.focus_filter(window, cx));
    }

    pub(crate) fn new_collection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs_reachable(cx) {
            self.workbench().update(cx, |w, cx| w.open_new_collection(window, cx));
        }
    }

    /// Keeps the newest first; called whenever the shown request changes.
    pub(crate) fn remember_recent(recent: &mut Vec<String>, path: Option<&str>) {
        let Some(path) = path else { return };
        if recent.first().is_some_and(|first| first == path) {
            return;
        }
        recent.retain(|p| p != path);
        recent.insert(0, path.to_string());
        recent.truncate(RECENT_LIMIT);
    }

    /// The overlay drawn over the whole window, if one is open.
    pub(crate) fn render_overlay(&self) -> Option<AnyElement> {
        Some(match self.overlay? {
            Overlay::QuickOpen => self.quick_open.clone().into_any_element(),
            Overlay::CheatSheet => self.cheat_sheet.clone().into_any_element(),
        })
    }

    /// Palette commands that would do nothing are not offered.
    pub(crate) fn offered_in_palette(id: CommandId) -> bool {
        !matches!(id, CommandId::CloseOverlays | CommandId::CommandPalette | CommandId::SearchMatchCase | CommandId::SearchWholeWord | CommandId::SearchRegex)
            && (crate::design_tokens::THEME_SWITCH_ENABLED || id != CommandId::ToggleTheme)
    }
}
