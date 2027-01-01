//! Root view: header over (collection tree | request editor + response | AI chat). Owns the UI
//! prefs, the settings window, the self-update banner and the keyboard shortcuts
//! (`app_shortcuts`); the three panels are their own entities.

use crate::app_root_panel_resize::PanelEdge;
use crate::app_root_tree_drawer::TreePlace;
use crate::design_tokens::{HEADER_H, text_size, tokens};
use crate::editor_panels::EditorPanels;
use crate::saved_editor_panels::{mirror_focused, saved_panels_of};
use crate::ui_prefs::UiPrefs;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub struct AppRoot {
    pub(crate) prefs: UiPrefs,
    /// Root focus so shortcuts work even when nothing else is focused.
    pub(crate) focus: FocusHandle,
    /// Wraps the AI chat panel: while it has the keyboard, an open modal must not take it back.
    pub(crate) chat_focus: FocusHandle,
    pub(crate) chat: Entity<crate::chat_sidebar::ChatSidebar>,
    /// Collection tree + request tabs, one `Workbench` per panel (`app_root_editor_panels`).
    pub(crate) panels: EditorPanels,
    /// The tree was asked for in a window without room for it: it lies over the editor (`app_root_tree_drawer`).
    pub(crate) tree_drawer: bool,
    /// "Settings" window (gear in the header) and whether it is shown.
    pub(crate) settings: Entity<crate::settings_view::SettingsView>,
    pub(crate) settings_open: bool,
    /// Monitor view (request log) and whether it replaces the centre area.
    pub(crate) monitor: Entity<crate::monitor_view::MonitorView>,
    pub(crate) monitor_open: bool,
    /// Everything that waits for the user (`app_root_approvals`), and whether it replaces the centre area.
    pub(crate) approvals: Entity<crate::approvals_view::ApprovalsView>,
    pub(crate) approvals_open: bool,
    /// Self-update check / banner / download (`app_update_ui`).
    pub(crate) update: crate::app_update_ui::AppUpdate,
    /// Quick open and the shortcuts cheat sheet (`app_root_overlays`).
    pub(crate) quick_open: Entity<crate::quick_open::QuickOpen>,
    pub(crate) cheat_sheet: Entity<crate::cheat_sheet::CheatSheet>,
    pub(crate) overlay: Option<crate::app_root_overlays::Overlay>,
    /// Who had the keyboard when the overlay opened.
    pub(crate) overlay_return: Option<FocusHandle>,
    /// Recent projects under the picker that was clicked (`project_picker_menu`).
    pub(crate) project_menu: Option<(Entity<crate::ui::ui_context_menu::ContextMenu>, Subscription)>,
    /// The menu of the header's profile chip, and the dialogs about profiles.
    pub(crate) profiles: crate::profiles::profile_actions::ProfileUi,
}

impl AppRoot {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut prefs = UiPrefs::load();
        text_size::set_font_scale(prefs.font_scale.unwrap_or(1.));
        let settings = Self::create_settings(window, cx);
        let chat = cx.new(|cx| crate::chat_sidebar::ChatSidebar::new(window, cx));
        let saved = saved_panels_of(&prefs);
        // Each knows of the others, also of those that open after it: what is unsaved there is not for it.
        let list = saved.panels.iter().map(|panel| Self::open_panel(panel, Some(&saved.same_project(panel.id)), window, cx)).collect();
        let panels = EditorPanels::new(list, saved.focused, saved.layout());
        mirror_focused(&mut prefs, saved);
        let workbench = panels.focused().workbench.clone();
        let monitor = Self::create_monitor(prefs.monitor_range.as_deref(), window, cx);
        let approvals = Self::create_approvals(window, cx);
        let quick_open = cx.new(|cx| crate::quick_open::QuickOpen::new(window, cx));
        let cheat_sheet = cx.new(|cx| crate::cheat_sheet::CheatSheet::new(window, cx));
        cx.subscribe_in(&quick_open, window, |root, _, event, window, cx| root.on_quick_open(event, window, cx)).detach();
        cx.subscribe_in(&cheat_sheet, window, |root, _, event, window, cx| root.on_cheat_sheet(event, window, cx)).detach();
        quick_open.update(cx, |q, cx| q.refresh_if_stale(workbench.read(cx).workspace(), cx));
        // A closed tab or menu may take the focused element with it: shortcuts must keep working.
        cx.on_focus_lost(window, |root, window, cx| window.focus(&root.focus, cx)).detach();
        let mut root = Self { quick_open, cheat_sheet, overlay: None, overlay_return: None, project_menu: None, profiles: Default::default(), prefs, focus: cx.focus_handle(), chat_focus: cx.focus_handle(), chat, panels, tree_drawer: false, settings, settings_open: false, monitor, monitor_open: false, approvals, approvals_open: false, update: Default::default() };
        root.mark_panels(cx);
        for id in root.panels.layout.order() {
            root.remember_environments(id, cx);
        }
        root.share_workspace_with_mcp(cx);
        Self::watch_agent_alerts(cx);
        root.apply_mcp_server_prefs(cx);
        cx.observe(&crate::schedule_service::status(cx), |_, _, cx| cx.notify()).detach();
        // A question the user did not start must be noticed even with the app in the background.
        cx.subscribe_in(&crate::send_question_queue::entity(cx), window, |_, _, event: &crate::send_question_queue::QuestionArrived, window, _| {
            if event.0 != req_core::caller_policy::Caller::User && !crate::offscreen_capture_mode::enabled() {
                crate::window_behavior::flash_taskbar(window);
            }
        })
        .detach();
        cx.observe_in(&crate::send_question_queue::entity(cx), window, |_, prompts, window, cx| prompts.update(cx, |prompts, cx| prompts.sync_focus(window, cx))).detach();
        root.start_update_check(false, cx);
        Self::greet_profile(cx);
        crate::error_reports::tell_and_watch(cx);
        if root.prefs.pinned {
            crate::window_behavior::set_always_on_top(window, true);
        }
        window.focus(&root.focus, cx);
        // Dev aid (screenshots): REQ_STUDIO_OPEN_SETTINGS=<section> opens Settings (names: `SettingsSection::from_dev_env`).
        if let Some(section) = crate::settings_view::SettingsSection::from_dev_env() {
            root.open_settings(section, window, cx);
        }
        // Dev aid (screenshots): REQ_STUDIO_OPEN_MONITOR=1 starts on Monitor.
        if cfg!(debug_assertions) && std::env::var("REQ_STUDIO_OPEN_MONITOR").is_ok_and(|v| v == "1") {
            root.open_monitor(window, cx);
        }
        root.follow_chat_in_settings(window, cx);
        let chat = root.chat.downgrade();
        root.monitor.update(cx, |monitor, cx| monitor.set_chat(chat, cx));
        cx.subscribe_in(&root.chat, window, |root, _, _: &crate::chat_sidebar::CloseChat, window, cx| root.toggle_chat(window, cx)).detach();
        cx.subscribe_in(&root.chat, window, |root, _, _: &crate::chat_sidebar::NeedsAttention, window, cx| {
            if !root.prefs.chat_open {
                root.toggle_chat(window, cx);
            }
        })
        .detach();
        // Closing the main window quits the app, unless unsaved edits could not be kept (then it asks first).
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            crate::send_question_queue::entity(cx).update(cx, |prompts, cx| prompts.deny_all(cx));
            // Outside the update below: what is saved here is stored before the root decides.
            weak.update(cx, |root, cx| root.leave_settings_fields(window, cx)).ok();
            let quit = weak.update(cx, |root, cx| {
                root.forget_profile_switch();
                root.may_quit(None, window, cx)
            });
            let quit = quit.unwrap_or(true);
            if quit {
                cx.quit();
            }
            quit
        });
        root
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_profile_name(window, cx);
        let tk = tokens(cx);
        let chat_w = self.chat_width(window);
        let beside_chat = self.width_beside_chat(window);
        let tree_place = self.place_tree(window);
        let centre = beside_chat - if tree_place == TreePlace::Beside { self.sidebar_width() } else { 0. };
        if self.monitor_open {
            self.monitor.update(cx, |monitor, _| monitor.width = centre);
        }
        if self.approvals_open {
            self.approvals.update(cx, |approvals, _| approvals.width = centre);
        }
        if self.settings_open {
            self.settings.update(cx, |settings, cx| settings.set_area_width(centre, cx));
        }
        let tree = (tree_place == TreePlace::Beside).then(|| self.render_tree(self.sidebar_width(), cx));
        let drawer = (tree_place == TreePlace::Over).then(|| self.render_tree_drawer(beside_chat, cx));
        // The editor column between the tree and the chat: modals and their scrim fill exactly this.
        let area = (centre, f32::from(window.viewport_size().height) - HEADER_H - self.update_banner_height());
        let main_content = div().relative().flex_1().min_w_0().h_full().map(|d| match (self.monitor_open, self.approvals_open) {
            (true, _) => d.child(self.monitor.clone()),
            (_, true) => d.child(self.approvals.clone()),
            _ => d.child(self.render_panels(area, cx)),
        });
        let root = v_flex()
            .id("app-root")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(tk.canvas)
            .text_color(tk.text)
            .text_size(px(text_size::body()))
            // Relative, so lines grow with the font-size setting.
            .line_height(relative(1.38))
            .child(self.render_header(window, cx))
            .children(self.render_update_banner(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .children(tree)
                    .child(main_content.children(drawer).children(self.render_settings(cx)).child(crate::ui::ui_toast::stack(cx)))
                    .when(self.prefs.chat_open, |d| {
                        d.child(
                            div()
                                .track_focus(&self.chat_focus)
                                .relative()
                                .flex_none()
                                .h_full()
                                .w(px(chat_w))
                                .child(self.chat.clone())
                                .child(Self::panel_resize_handle(PanelEdge::Chat, cx)),
                        )
                    }),
            )
            .children(self.project_menu.as_ref().map(|(menu, _)| menu.clone()))
            .children(self.profiles.menu.as_ref().map(|(menu, _)| menu.clone()))
            .children(self.render_profile_dialog())
            .children(self.render_overlay());
        let root = root.child(crate::send_question_queue::entity(cx));
        let root = Self::on_panel_divider_drop(Self::on_panel_resize(root, cx), cx);
        crate::app_shortcuts::on_root_actions(root, cx)
    }
}
