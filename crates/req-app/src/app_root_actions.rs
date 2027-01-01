//! AppRoot behaviour behind shortcuts and window conveniences: the chat panel toggle,
//! always-on-top pin, theme, saving UI prefs.

use crate::app_root::AppRoot;
use gpui_kit::*;

impl AppRoot {
    /// Ctrl+L / header button: show or hide the AI chat panel (remembered); opening focuses its input.
    pub(crate) fn toggle_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.chat_open = !self.prefs.chat_open;
        self.save_prefs();
        if self.prefs.chat_open {
            self.chat.update(cx, |chat, cx| chat.focus_input(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(crate) fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.pinned = !self.prefs.pinned;
        crate::window_behavior::set_always_on_top(window, self.prefs.pinned);
        self.save_prefs();
        cx.notify();
    }

    /// Theme switch from the header, remembered.
    pub(crate) fn set_dark(&mut self, dark: bool, window: &mut Window, _cx: &mut Context<Self>) {
        use gpui_kit::component::theme::ThemeMode;
        crate::design_tokens::apply_app_theme(if dark { ThemeMode::Dark } else { ThemeMode::Light }, _cx);
        self.prefs.dark = Some(dark);
        self.save_prefs();
        window.refresh();
    }

    /// Keeps those who read projects by themselves in step with the panels: schedules and the Approvals list with every
    /// open project, the AI chat and the MCP server with what each panel shows.
    pub(crate) fn share_workspace_with_mcp(&self, cx: &mut Context<Self>) {
        crate::open_projects::sync(&self.panels, cx);
        let open = crate::open_projects::list(cx);
        self.approvals.update(cx, |approvals, cx| approvals.set_projects(open, cx));
        self.share_panels_with_agents(cx);
    }

    /// Starts / stops the app's own MCP server as the prefs say (a token is made on first use).
    pub(crate) fn apply_mcp_server_prefs(&mut self, cx: &mut Context<Self>) {
        if self.prefs.mcp_server_enabled && self.prefs.mcp_server_token.is_empty() {
            self.prefs.mcp_server_token = crate::mcp_runtime::new_token();
            self.save_prefs();
        }
        let port = self.mcp_port(cx);
        crate::mcp_runtime::apply_server_settings(self.prefs.mcp_server_enabled, port, &self.prefs.mcp_server_token.clone(), self.prefs.mcp_permissions(), cx);
    }

    /// The one in the settings, else the one the profile was given when it was made.
    pub(crate) fn mcp_port(&self, cx: &App) -> u16 {
        self.prefs.mcp_server_port.unwrap_or_else(|| crate::profiles::profiles_state::get(cx).first_mcp_port())
    }

    pub(crate) fn save_prefs(&self) {
        self.prefs.save();
    }

    /// Remembers where the window is (restored on the next start).
    pub(crate) fn remember_window(&mut self, window: &Window) {
        if let Some(rect) = self.window_rect_for_prefs(window) {
            self.prefs.window = Some(rect);
            self.save_prefs();
        }
    }

    /// Window origin + size for the prefs; `None` for a minimized / absurd rectangle.
    pub(crate) fn window_rect_for_prefs(&self, window: &Window) -> Option<[f32; 4]> {
        let b = window.window_bounds().get_bounds();
        let rect = [f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)];
        (rect[2] >= 760. && rect[3] >= 520. && rect[0] > -20000. && rect[1] > -20000.).then_some(rect)
    }
}
