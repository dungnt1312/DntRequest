//! "View as agent": the answer of the real `read_environment` tool for the chosen environment, so what is shown here
//! cannot promise more than the tool does.

use super::super::name_value_table::{NameValueCells, NameValueTable};
use super::super::settings_page::{TYPE_W, caption, mono, read_cell};
use super::CollectionSettingsView;
use super::variable_type::VariableType;
use crate::design_tokens::{EDITOR_PANEL_NARROW_W, space, tokens};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{Disableable as _, v_flex};
use gpui_kit::*;
use req_core::api_tool_registry::{ToolContext, default_registry};
use req_core::caller_policy::Caller;
use serde_json::{Value, json};
use std::sync::Arc;

const REST: &str = "This is the answer of the read_environment tool. In responses, secret values and login headers such as Set-Cookie are hidden from agents too, but a new token in a response body (a login answer) is visible to them.";

/// What stands in place of a value, and whether it is one.
fn shown_value(variable: &Value) -> (String, bool) {
    match variable["value"].as_str() {
        Some(value) => (value.to_string(), true),
        None if variable["set_on_this_computer"] == false => ("Not set on this computer".into(), false),
        None => ("Hidden from agents".into(), false),
    }
}

impl CollectionSettingsView {
    pub(super) fn refresh_preview(&mut self) {
        let Some(name) = self.editor.as_ref().map(|e| e.name.clone()) else {
            self.preview = Ok(Value::Null);
            return;
        };
        let ctx = ToolContext {
            workspace: self.workspace.clone(),
            environments: Default::default(),
            confirm_delete: Arc::new(|_| false),
            caller: Caller::Chat,
            confirm_send: Arc::new(|_| false),
            log: None,
            cancel: None,
            agent: Default::default(),
        };
        let args = json!({"collection": self.collection, "environment": name});
        self.preview = default_registry().run(&ctx, "read_environment", &args).map_err(|err| format!("{err:#}").into());
    }

    pub(super) fn environment_width(&self) -> f32 {
        if self.is_narrow() { self.width } else { self.width - super::environment_list::LIST_W }
    }

    fn render_agent_variable(&self, grid: NameValueTable, index: usize, variable: &Value, cx: &App) -> Div {
        let tk = tokens(cx);
        let kind = match (&variable["source"], variable["secret"] == true) {
            (source, _) if source == "command" => VariableType::Command,
            (_, true) => VariableType::Secret,
            _ => VariableType::Text,
        };
        let (value, is_value) = shown_value(variable);
        let value = if is_value { mono(read_cell(value, tk.text, None, cx), cx) } else { read_cell(value, tk.text_secondary, None, cx) };
        grid.row(NameValueCells {
            check: Some(Checkbox::new(("agent-variable-on", index)).checked(variable["enabled"] != false).disabled(true).into_any_element()),
            name: mono(read_cell(variable["key"].as_str().unwrap_or_default().to_string(), tk.text, None, cx), cx).into_any_element(),
            kind: Some(div().w(px(TYPE_W)).px(space::MD).child(kind.element(cx)).into_any_element()),
            value: value.into_any_element(),
            delete: None,
        })
    }

    pub(super) fn render_agent_view(&self, cx: &App) -> Div {
        let tk = tokens(cx);
        let variables = match &self.preview {
            Err(err) => return div().text_color(tk.danger).child(err.clone()),
            Ok(answer) => answer["variables"].as_array().cloned().unwrap_or_default(),
        };
        let grid = NameValueTable::ENVIRONMENT.narrow(self.environment_width() < EDITOR_PANEL_NARROW_W);
        let rows: Vec<_> = variables.iter().enumerate().map(|(index, variable)| self.render_agent_variable(grid, index, variable, cx)).collect();
        let empty = rows.is_empty().then(|| caption("No variables.", tk.text_secondary));
        v_flex().w_full().gap(space::LG).child(v_flex().w_full().children(grid.head(cx)).children(rows).children(empty)).child(caption(REST, tk.text_secondary))
    }
}

#[cfg(test)]
mod tests {
    use super::shown_value;
    use serde_json::json;

    #[test]
    fn a_value_is_shown_only_when_the_tool_gave_it() {
        assert_eq!(shown_value(&json!({"key": "base", "value": "http://x"})), ("http://x".to_string(), true));
        assert_eq!(shown_value(&json!({"key": "token", "secret": true})), ("Hidden from agents".to_string(), false));
        assert_eq!(shown_value(&json!({"key": "k", "secret": true, "set_on_this_computer": false})), ("Not set on this computer".to_string(), false));
    }
}
