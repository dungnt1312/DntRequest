//! Two sections of Settings about MCP, one page each:
//! - MCP server: the app's own server (`own_server_panel`), what agents may do beyond the permissions right now
//!   (`agent_access_rows`) and what they did lately (`recent_calls`).
//! - MCP connections: the external servers as a table (`server_list`). What is opened from it takes its place and has a
//!   "Back" button: one server (`server_detail`, `tool_list`, `try_tool_panel`), `server_form`, `json_list_editor`.

mod agent_access_rows;
mod json_list_editor;
pub(crate) mod manager_widgets;
mod own_server_panel;
mod recent_calls;
mod server_changes;
mod server_detail;
mod server_form;
mod server_list;
mod tool_list;
mod try_tool_panel;

use crate::settings_view::self_saving_field::{SelfSavingField, is_left};
use gpui_kit::*;
use req_core::mcp_server_config_store::{McpServerConfig, load_mcp_servers};
use req_core::mcp_tool_permissions::McpPermissions;
use req_core::request_log_query::LogRow;
use std::time::Instant;

/// The app's own MCP server settings as the manager mirrors them; `AppRoot` owns and stores them.
#[derive(Clone, Default, PartialEq)]
pub struct McpExpose {
    pub enabled: bool,
    pub port: u16,
    pub token: String,
    pub permissions: McpPermissions,
}

/// The owner changed something about the app's own server.
pub struct ExposeChanged(pub McpExpose);

/// What the manager stores itself, or refused to: a port, a form, the list of external servers.
pub enum ManagerSaved {
    Stored,
    Refused,
}

/// "Activity today" was opened.
pub struct ShowAgentActivity;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ManagerPage {
    OwnServer,
    Connections,
}

/// What MCP connections shows.
enum Place {
    List,
    Server,
    Form(Box<server_form::ServerForm>),
    Json(json_list_editor::JsonList),
    Try(Box<try_tool_panel::TryTool>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ServerTab {
    Tools,
    Log,
}

pub struct McpManagerView {
    /// The room it is drawn in, told by the settings window.
    pub width: f32,
    page: ManagerPage,
    expose: McpExpose,
    servers: Vec<McpServerConfig>,
    selected: Option<String>,
    place: Place,
    tab: ServerTab,
    /// Env / header values of the selected server are shown.
    revealed: bool,
    /// "Remove" was pressed once.
    confirm_remove: bool,
    /// Why the last change was not made.
    problem: Option<SharedString>,
    port: SelfSavingField,
    token_shown: bool,
    snippet_json: bool,
    recent_sends: Vec<LogRow>,
    /// Tool calls of the chat and MCP agents since midnight; `None` until read.
    actions_today: Option<u64>,
    polling: bool,
    drawn_at: Instant,
}

impl EventEmitter<ExposeChanged> for McpManagerView {}
impl EventEmitter<ManagerSaved> for McpManagerView {}
impl EventEmitter<ShowAgentActivity> for McpManagerView {}

impl McpManagerView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = SelfSavingField::new("47821", window, cx);
        cx.subscribe_in(&port.input, window, |this, _, event, window, cx| {
            if is_left(event) {
                this.leave_port(window, cx);
            }
        })
        .detach();
        Self {
            width: 0.,
            page: ManagerPage::OwnServer,
            expose: McpExpose::default(),
            servers: Vec::new(),
            selected: None,
            place: Place::List,
            tab: ServerTab::Tools,
            revealed: false,
            confirm_remove: false,
            problem: None,
            port,
            token_shown: false,
            snippet_json: false,
            recent_sends: Vec::new(),
            actions_today: None,
            polling: false,
            drawn_at: Instant::now(),
        }
    }

    /// Fresh values each time Settings opens; secrets are hidden again.
    pub fn open(&mut self, expose: McpExpose, window: &mut Window, cx: &mut Context<Self>) {
        self.port.show(expose.port.to_string(), window, cx);
        self.expose = expose;
        self.servers = load_mcp_servers();
        self.token_shown = false;
        self.go(Place::List, cx);
    }

    /// What a page had open stays: the user may only have looked something up in another section.
    pub fn show_page(&mut self, page: ManagerPage, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    pub fn set_expose(&mut self, expose: McpExpose, window: &mut Window, cx: &mut Context<Self>) {
        // A text that was refused stays, unless there is another port now.
        if expose.port != self.expose.port || !self.port.is_refused() {
            self.port.show(expose.port.to_string(), window, cx);
        }
        self.expose = expose;
        cx.notify();
    }

    pub fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.port.take_back(window, cx)
    }

    pub fn port_refused(&self) -> bool {
        self.port.is_refused()
    }

    /// Names what is shown, for the place it is scrolled to.
    pub fn place(&self) -> &'static str {
        match (self.page, &self.place) {
            (ManagerPage::OwnServer, _) => "own",
            (_, Place::List) => "list",
            (_, Place::Server) => "server",
            (_, Place::Form(_)) => "form",
            (_, Place::Json(_)) => "json",
            (_, Place::Try(_)) => "try",
        }
    }

    /// To another place, where values are hidden and nothing is half confirmed.
    fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        (self.place, self.revealed, self.confirm_remove, self.problem) = (place, false, false, None);
        cx.notify();
    }

    fn select(&mut self, name: String, cx: &mut Context<Self>) {
        self.selected = Some(name);
        self.go(Place::Server, cx);
    }

    fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        self.problem = Some(text.into());
        cx.emit(ManagerSaved::Refused);
        cx.notify();
    }
}

impl Render for McpManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn_at = Instant::now();
        self.poll(window, cx);
        if self.page == ManagerPage::OwnServer {
            return self.own_server(cx);
        }
        match &self.place {
            Place::List => self.server_list(cx),
            Place::Server => self.server_detail(cx),
            Place::Form(form) => self.server_form(form, cx),
            Place::Json(json) => self.json_list(json, cx),
            Place::Try(tool) => self.try_tool(tool, cx),
        }
    }
}
