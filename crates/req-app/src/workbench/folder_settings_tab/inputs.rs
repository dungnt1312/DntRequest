//! The inputs of the folder settings: made from the saved settings and read back into them.

use super::super::request_tab::AuthKind;
use super::super::docs_section::docs_state;
use super::{FolderSettingsView, Table};
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::*;
use req_core::folder_settings::FolderSettings;
use req_core::request_model::{AuthConfig, KeyValue};

pub(super) struct Row {
    /// Stable for element ids.
    pub id: u64,
    pub key: Entity<InputState>,
    pub value: Entity<InputState>,
    pub enabled: bool,
    pub description: String,
    _subs: [Subscription; 2],
}

impl Row {
    pub fn is_empty(&self, cx: &App) -> bool {
        self.key.read(cx).value().is_empty() && self.value.read(cx).value().is_empty()
    }
}

pub(super) struct Inputs {
    pub base_url: Entity<InputState>,
    pub auth: AuthKind,
    pub token: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub api_key: Entity<InputState>,
    pub api_value: Entity<InputState>,
    pub in_query: bool,
    pub headers: Vec<Row>,
    pub variables: Vec<Row>,
    pub docs: Entity<EditorState>,
    _subs: Vec<Subscription>,
}

impl FolderSettingsView {
    fn input(text: &str, placeholder: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>) -> (Entity<InputState>, Subscription) {
        let text = text.to_string();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder).masked(masked);
            state.set_value(text, window, cx);
            state
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.add_empty_rows(window, cx);
                this.schedule_save(window, cx);
            }
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.save_now(cx),
            InputEvent::Focus => {}
        });
        (input, sub)
    }

    pub(super) fn row(table: Table, kv: &KeyValue, next_row: &mut u64, window: &mut Window, cx: &mut Context<Self>) -> Row {
        *next_row += 1;
        let name = if table == Table::Headers { "New header" } else { "New variable" };
        let (key, key_sub) = Self::input(&kv.key, name, false, window, cx);
        let (value, value_sub) = Self::input(&kv.value, "Value", false, window, cx);
        Row { id: *next_row, key, value, enabled: kv.enabled, description: kv.description.clone(), _subs: [key_sub, value_sub] }
    }

    pub(super) fn inputs(settings: &FolderSettings, next_row: &mut u64, window: &mut Window, cx: &mut Context<Self>) -> Inputs {
        let (auth, token, username, password, api_key, api_value, in_query) = match &settings.auth {
            AuthConfig::Inherit => (AuthKind::Inherit, "", "", "", "", "", false),
            AuthConfig::None => (AuthKind::None, "", "", "", "", "", false),
            AuthConfig::Bearer { token } => (AuthKind::Bearer, token.as_str(), "", "", "", "", false),
            AuthConfig::Basic { username, password } => (AuthKind::Basic, "", username.as_str(), password.as_str(), "", "", false),
            AuthConfig::Oauth2 => (AuthKind::Oauth2, "", "", "", "", "", false),
            AuthConfig::ApiKey { key, value, in_query } => (AuthKind::ApiKey, "", "", "", key.as_str(), value.as_str(), *in_query),
        };
        let mut subs = Vec::new();
        let mut make = |text: &str, placeholder: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            let (input, sub) = Self::input(text, placeholder, masked, window, cx);
            subs.push(sub);
            input
        };
        let base_url = make(&settings.base_url, "https://api.example.com/v1 or {{host}}/v1", false, window, cx);
        let token = make(token, "{{token}}", false, window, cx);
        let username = make(username, "Username", false, window, cx);
        let password = make(password, "{{password}}", false, window, cx);
        let api_key = make(api_key, "Header or parameter name, e.g. X-API-Key", false, window, cx);
        let api_value = make(api_value, "{{api_key}}", false, window, cx);
        // With the empty row at the end.
        let mut rows = |table: Table, saved: &[KeyValue]| saved.iter().chain([&KeyValue::default()]).map(|kv| Self::row(table, kv, next_row, window, cx)).collect();
        let (headers, variables) = (rows(Table::Headers, &settings.headers), rows(Table::Variables, &settings.variables));
        let docs = cx.new(|cx| docs_state(&settings.docs, window, cx));
        subs.push(cx.subscribe_in(&docs, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.schedule_save(window, cx),
            InputEvent::Blur => this.save_now(cx),
            _ => {}
        }));
        Inputs { base_url, auth, token, username, password, api_key, api_value, in_query, headers, variables, docs, _subs: subs }
    }

    pub(super) fn current(&self, cx: &App) -> FolderSettings {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let i = &self.inputs;
        let rows = |rows: &[Row]| {
            rows.iter()
                .map(|r| KeyValue { key: text(&r.key), value: text(&r.value), enabled: r.enabled, description: r.description.clone() })
                .filter(|kv| !kv.key.is_empty() || !kv.value.is_empty())
                .collect()
        };
        FolderSettings {
            base_url: text(&i.base_url).trim().to_string(),
            auth: match i.auth {
                AuthKind::Inherit => AuthConfig::Inherit,
                AuthKind::None => AuthConfig::None,
                AuthKind::Bearer => AuthConfig::Bearer { token: text(&i.token) },
                AuthKind::Basic => AuthConfig::Basic { username: text(&i.username), password: text(&i.password) },
                AuthKind::Oauth2 => AuthConfig::Oauth2,
                AuthKind::ApiKey => AuthConfig::ApiKey { key: text(&i.api_key), value: text(&i.api_value), in_query: i.in_query },
            },
            headers: rows(&i.headers),
            variables: rows(&i.variables),
            // Edited in the hook pane, but part of the file.
            hooks: self.base.hooks.clone(),
            docs: i.docs.read(cx).value().to_string(),
        }
    }
}
