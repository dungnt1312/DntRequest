//! `AppRoot` side of the "Settings" window: open / close, the scrim, and applying what the window
//! asks for (theme, font size, saved AI settings), with an answer on how it was stored. The font scale is remembered
//! in the UI prefs and applied at start-up.

use crate::app_root::AppRoot;
use crate::design_tokens::text_size;
use crate::settings_view::{SettingsEvent, SettingsSection, SettingsView};
use crate::mcp_runtime::McpRuntime;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use req_core::app_update_state::UpdateState;
use req_core::chat_preferences::ChatPreferences;
use req_core::mcp_tool_permissions::ToolGroup;

impl AppRoot {
    /// What the chat and Settings tell each other (called once from `AppRoot::new`).
    pub(crate) fn follow_chat_in_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Its own switch for this is in reach beside the open Settings.
        cx.observe(&self.chat, |root, chat, cx| {
            let review = chat.read(cx).preferences.review_changes;
            root.settings.update(cx, |settings, cx| settings.set_chat_review(review, cx));
        })
        .detach();
        cx.subscribe_in(&self.chat, window, |root, _, _: &crate::chat_sidebar::OpenAiSettings, window, cx| {
            root.open_settings(SettingsSection::AiChat, window, cx)
        })
        .detach();
    }

    /// The settings entity + its event wiring (called once from `AppRoot::new`).
    pub(crate) fn create_settings(window: &mut Window, cx: &mut Context<Self>) -> Entity<SettingsView> {
        let view = cx.new(|cx| SettingsView::new(window, cx));
        cx.subscribe_in(&view, window, |root, _, event: &SettingsEvent, window, cx| match event {
            SettingsEvent::Close => root.close_settings(window, cx),
            SettingsEvent::SetDark(dark) => {
                root.set_dark(*dark, window, cx);
                root.note_settings_saved(cx);
            }
            SettingsEvent::SetFontScale(scale) => {
                root.set_font_scale(*scale, window, cx);
                root.note_settings_saved(cx);
            }
            SettingsEvent::McpExposeChanged(expose) => {
                root.prefs.mcp_server_enabled = expose.enabled;
                root.prefs.mcp_server_port = Some(expose.port);
                root.prefs.mcp_server_token = expose.token.clone();
                root.prefs.mcp_permissions = Some(expose.permissions);
                crate::profiles::profiles_state::note_port(expose.port, cx);
                root.apply_mcp_server_prefs(cx);
                root.note_settings_saved(cx);
                // A token made on first enable goes back to the window.
                let expose = root.mcp_expose(cx);
                root.settings.update(cx, |view, cx| view.set_mcp_expose(expose, window, cx));
            }
            SettingsEvent::ApprovalPreset(strict) => {
                root.prefs.mcp_permissions = Some(root.prefs.mcp_permissions().with_preset(*strict));
                [ToolGroup::Write, ToolGroup::Delete].into_iter().for_each(|group| cx.global::<McpRuntime>().session_allows.revoke_group(group));
                root.apply_mcp_server_prefs(cx);
                // Both are written, and either may have failed.
                let (permissions, review) = (root.prefs.try_save(), root.set_chat_review(*strict, cx));
                root.note_in_settings(permissions.and(review), cx);
                let expose = root.mcp_expose(cx);
                root.settings.update(cx, |view, cx| view.set_mcp_expose(expose, window, cx));
            }
            SettingsEvent::ChatReview(on) => {
                let result = root.set_chat_review(*on, cx);
                root.note_in_settings(result, cx);
            }
            SettingsEvent::ShowAgentActivity => root.open_agent_activity(window, cx),
            SettingsEvent::RetentionSaved(days, max_mb) => {
                root.prefs.log_retention_days = Some(*days);
                root.prefs.log_max_mb = Some(*max_mb);
                root.note_settings_saved(cx);
                // Applied at once; pruning reads the saved prefs.
                let log = crate::request_log_service::handle(cx);
                cx.background_spawn(async move { log.prune() }).detach();
            }
            SettingsEvent::SecretBackup(request) => root.open_secret_backup(*request, window, cx),
            SettingsEvent::Profile(request) => root.on_profile_request(request, window, cx),
            SettingsEvent::SetAutoUpdate(on) => {
                root.set_auto_update(*on);
                let stored = UpdateState::load().auto_check == *on;
                root.note_in_settings(if stored { Ok(()) } else { Err(anyhow::anyhow!("the update settings cannot be written")) }, cx);
            }
            SettingsEvent::UpdateSourceSaved => root.update_source_changed(cx),
            SettingsEvent::CheckUpdateNow => root.start_update_check(true, cx),
            SettingsEvent::Saved(settings) => {
                let settings = settings.clone();
                root.chat.update(cx, |chat, cx| chat.apply_settings(settings, cx));
            }
        })
        .detach();
        view
    }

    /// Stores the prefs and tells Settings how that went.
    fn note_settings_saved(&self, cx: &mut Context<Self>) {
        self.note_in_settings(self.prefs.try_save(), cx);
    }

    /// How a change was stored. What was typed last is stored while Settings closes, so a failure then is a toast.
    fn note_in_settings(&self, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        self.settings.update(cx, |view, cx| view.note_saved(result, cx));
        if !self.settings_open {
            self.toast_settings_error(cx);
        }
    }

    fn toast_settings_error(&self, cx: &mut Context<Self>) {
        if let Some(why) = self.settings.update(cx, |view, _| view.take_error()) {
            ui_toast::show(Toast::error(why), cx);
        }
    }

    fn set_chat_review(&self, on: bool, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.chat.update(cx, |chat, cx| chat.set_review(on, cx));
        anyhow::ensure!(ChatPreferences::load().review_changes == on, "the preferences of the chat cannot be written");
        Ok(())
    }

    /// What was typed into a field of Settings and not left yet.
    pub(crate) fn leave_settings_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.settings.update(cx, |view, cx| view.leave_fields(window, cx));
        }
    }

    fn mcp_expose(&self, cx: &App) -> crate::settings_view::McpExpose {
        crate::settings_view::McpExpose {
            enabled: self.prefs.mcp_server_enabled,
            port: self.mcp_port(cx),
            token: self.prefs.mcp_server_token.clone(),
            permissions: self.prefs.mcp_permissions(),
        }
    }

    /// Opens the window on `section` with the live values.
    pub(crate) fn open_settings(&mut self, section: SettingsSection, window: &mut Window, cx: &mut Context<Self>) {
        let dark = cx.theme().mode.is_dark();
        let scale = text_size::font_scale();
        let expose = self.mcp_expose(cx);
        self.settings.update(cx, |view, cx| view.open(section, dark, scale, expose, window, cx));
        self.settings_open = true;
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open {
            self.leave_settings_fields(window, cx);
            self.settings_open = false;
            self.toast_settings_error(cx);
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Font size: applied app-wide at once and remembered.
    pub(crate) fn set_font_scale(&mut self, scale: f32, window: &mut Window, _cx: &mut Context<Self>) {
        text_size::set_font_scale(scale);
        self.prefs.font_scale = Some(scale);
        self.save_prefs();
        window.refresh();
    }

    /// Scrim + centred window, or nothing.
    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_open {
            return None;
        }
        Some(
            crate::ui::ui_modal::modal_layer("settings-scrim", cx)
                .on_click(cx.listener(|root, _, window, cx| root.close_settings(window, cx)))
                .child(self.settings.clone())
                .into_any_element(),
        )
    }
}
