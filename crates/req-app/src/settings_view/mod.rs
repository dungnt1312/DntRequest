//! "Settings": the app's one settings window, opened from the gear in the top bar (and from the AI panel). Left, the
//! sections in groups (`settings_section`); right, the active one:
//! - General: Appearance, Shortcuts (`appearance_and_shortcuts`), Profiles, Storage.
//! - Agents: Permissions (MCP agents, approvals, presets), AI chat (provider), MCP server and MCP connections (`mcp_manager_view`).
//! - Network: Certificates. Last, About: version and where updates come from.
//! Everything saves itself, a text when its field is left (`self_saving_field`); only the forms have a button.
//! The owner (`AppRoot`) draws the scrim, applies what the events ask for and answers with `note_saved`.

mod about;
mod ai_chat;
mod appearance_and_shortcuts;
mod certificate_form;
mod certificates;
mod permissions;
mod profiles;
mod provider_change;
pub(crate) mod secret_backup;
pub(crate) mod self_saving_field;
mod save_note;
mod settings_frame;
mod settings_section;
pub(crate) mod settings_table;
mod storage;

pub use crate::mcp_manager_view::McpExpose;
use crate::mcp_manager_view::{ExposeChanged, ManagerPage, ManagerSaved, McpManagerView, ShowAgentActivity};
use crate::ui::ui_context_menu::OpenMenu;
pub use settings_section::SettingsSection;

use gpui_kit::*;
use req_core::llm_provider_settings::LlmSettings;

/// What `AppRoot` must apply.
pub enum SettingsEvent {
    Close,
    SetDark(bool),
    SetFontScale(f32),
    /// Saved provider of the AI chat (the chat panel reloads it).
    Saved(LlmSettings),
    /// The app's own MCP server, or what MCP agents may do, changed.
    McpExposeChanged(McpExpose),
    /// Permissions > a preset was chosen: what belongs to it elsewhere. `true` = Strict.
    ApprovalPreset(bool),
    /// Permissions > whether changes of the chat wait for "Apply".
    ChatReview(bool),
    /// MCP server > "Activity today" was opened.
    ShowAgentActivity,
    /// Storage > request log retention: (days, max size in MB).
    RetentionSaved(u32, u32),
    /// Storage > "Back up..." or "Restore...".
    SecretBackup(secret_backup::SecretBackupRequest),
    /// Profiles > an action of a profile, or "New profile".
    Profile(crate::profiles::profile_actions::ProfileRequest),
    /// About > "Check automatically".
    SetAutoUpdate(bool),
    /// About > another "Update source" was saved.
    UpdateSourceSaved,
    /// About > "Check for updates" (the result comes back through `set_update_note`).
    CheckUpdateNow,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

pub struct SettingsView {
    section: SettingsSection,
    focus: FocusHandle,
    /// Room for the active section, told by the root view.
    content_w: f32,
    /// The sections are icons only: there is no room for their names.
    narrow_nav: bool,
    /// How the last save ended (`save_note`).
    saved: save_note::SaveNote,
    /// Mirrors of the live values, refreshed by `open`.
    dark: bool,
    font_scale: f32,
    ai: ai_chat::AiFields,
    /// MCP server and MCP connections, an entity of their own.
    mcp: Entity<McpManagerView>,
    approvals: permissions::ShownApprovals,
    certificates: certificates::Certificates,
    retention: storage::RetentionFields,
    /// Bytes of each profile's data folder, counted when Settings opens.
    profile_sizes: Vec<(req_core::profile_registry::ProfileKey, u64)>,
    profile_menu: OpenMenu,
    about: about::AboutFields,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mcp = cx.new(|cx| McpManagerView::new(window, cx));
        cx.subscribe(&mcp, |_, _, event: &ExposeChanged, cx| cx.emit(SettingsEvent::McpExposeChanged(event.0.clone()))).detach();
        cx.subscribe(&mcp, |_, _, _: &ShowAgentActivity, cx| cx.emit(SettingsEvent::ShowAgentActivity)).detach();
        cx.subscribe(&mcp, |this, _, event: &ManagerSaved, cx| match event {
            ManagerSaved::Stored => this.note_saved(Ok(()), cx),
            ManagerSaved::Refused => this.forget_saved(),
        })
        .detach();
        // Its page decides how this window scrolls.
        cx.observe(&mcp, |_, _, cx| cx.notify()).detach();
        Self {
            section: SettingsSection::Appearance,
            focus: cx.focus_handle(),
            content_w: 0.,
            narrow_nav: false,
            saved: None,
            dark: true,
            font_scale: 1.,
            ai: ai_chat::AiFields::new(window, cx),
            mcp,
            approvals: permissions::ShownApprovals::load(),
            certificates: certificates::Certificates::new(window, cx),
            retention: storage::RetentionFields::new(window, cx),
            profile_sizes: Vec::new(),
            profile_menu: None,
            about: about::AboutFields::new(window, cx),
        }
    }

    /// Shows `section` with the current values (settings files re-read, so edits made elsewhere show).
    pub fn open(&mut self, section: SettingsSection, dark: bool, font_scale: f32, mcp_expose: McpExpose, window: &mut Window, cx: &mut Context<Self>) {
        self.mcp.update(cx, |view, cx| view.open(mcp_expose, window, cx));
        (self.dark, self.font_scale) = (dark, font_scale);
        self.approvals = permissions::ShownApprovals::load();
        self.ai.load(window, cx);
        self.certificates.form.clear(window, cx);
        self.certificates.open();
        self.retention.load(window, cx);
        self.about.load(window, cx);
        crate::profiles::profiles_state::refresh(cx);
        self.measure_profiles(cx);
        window.focus(&self.focus, cx);
        self.saved = None;
        self.show_section(section, window, cx);
    }

    fn show_section(&mut self, section: SettingsSection, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_fields(window, cx);
        self.section = section;
        // An error stays until something is stored: it may be about what was just left.
        self.forget_saved();
        let page = if section == SettingsSection::McpConnections { ManagerPage::Connections } else { ManagerPage::OwnServer };
        self.mcp.update(cx, |mcp, cx| mcp.show_page(page, cx));
        cx.notify();
    }

    /// Stores what was typed, as leaving the field does: before Settings closes or shows another section.
    pub fn leave_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_ai_fields(window, cx);
        self.leave_retention_fields(window, cx);
        self.leave_update_source(window, cx);
        self.mcp.update(cx, |mcp, cx| mcp.leave_port(window, cx));
    }

    /// Esc: takes back what is being typed. `false` = nothing was, so Esc is for the window.
    pub fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.ai.take_back(window, cx) || self.retention.take_back(window, cx) || self.about.take_back(window, cx) || self.mcp.update(cx, |mcp, cx| mcp.take_back(window, cx))
    }

    /// `AppRoot` applied a change to the app's own MCP server (for example made the first token).
    pub fn set_mcp_expose(&mut self, expose: McpExpose, window: &mut Window, cx: &mut Context<Self>) {
        self.mcp.update(cx, |view, cx| view.set_expose(expose, window, cx));
    }

    /// The chat has a switch of its own for it.
    pub fn set_chat_review(&mut self, review: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.approvals.chat_review, review) != review {
            cx.notify();
        }
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.section {
            SettingsSection::Appearance => self.appearance(cx),
            SettingsSection::Shortcuts => self.shortcuts(cx),
            SettingsSection::Profiles => self.profiles(cx),
            SettingsSection::Storage => self.storage(cx),
            SettingsSection::Permissions => self.permissions(cx),
            SettingsSection::AiChat => self.ai_chat(cx),
            SettingsSection::McpServer | SettingsSection::McpConnections => div().w_full().child(self.mcp.clone()),
            SettingsSection::Certificates => self.certificates(cx),
            SettingsSection::About => self.about(cx),
        };
        self.frame(body, cx)
    }
}
