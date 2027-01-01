//! What an agent sets in one environment: one variable (`set_environment_variable`) or several at once
//! (`set_variables`), and what a call of these tools asks for. Holds values that may be secrets, so no `Debug`.

use crate::agent_environment_choice::environment_of_call;
use crate::api_tool_registry::{ToolContext, optional_str, required_str};
use crate::environment_store::{EnvVar, Environment};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;
use std::collections::BTreeSet;

pub(crate) const SET_VARIABLE: &str = "set_environment_variable";
pub(crate) const SET_VARIABLES: &str = "set_variables";
pub(crate) const MAX_VARIABLES_PER_CALL: usize = 100;

#[derive(Clone)]
pub struct VariableEdit {
    /// Without spaces around it.
    pub key: String,
    /// `None` = the value stays; a new variable is empty, for the user to fill in.
    pub value: Option<String>,
    pub secret: Option<bool>,
    pub enabled: Option<bool>,
    /// Refused for a variable the user switched off. Else it gets the value and stays off.
    pub only_enabled: bool,
    /// The variable goes, all rows of the name. Then nothing else is set.
    pub remove: bool,
}

impl VariableEdit {
    pub fn is_of(&self, variable: &EnvVar) -> bool {
        variable.key.trim() == self.key
    }

    /// Without a check whether it is allowed. Every row of the name gets the value, so none keeps a stale one. What is
    /// secret stays secret, what is off stays off unless it is switched on, and what is new is secret unless said otherwise.
    pub fn apply(&self, variables: &mut Vec<EnvVar>) {
        if self.remove {
            return variables.retain(|v| !self.is_of(v));
        }
        let was_secret = variables.iter().any(|v| v.secret && self.is_of(v));
        let mut found = false;
        for variable in variables.iter_mut().filter(|v| self.is_of(v)) {
            variable.secret = was_secret || self.secret.unwrap_or(variable.secret);
            variable.enabled = self.enabled.unwrap_or(variable.enabled);
            if let Some(value) = &self.value {
                variable.value = value.clone();
            }
            found = true;
        }
        if !found {
            let new = EnvVar::new(self.key.as_str(), self.value.clone().unwrap_or_default());
            variables.push(EnvVar { secret: self.secret.unwrap_or(true), enabled: self.enabled.unwrap_or(true), ..new });
        }
    }

    /// Whether it takes a value away from the user that nobody can see afterwards: a secret gets another one, is
    /// switched off or removed, or a visible variable becomes one.
    pub fn replaces_secret(&self, variables: &[EnvVar]) -> bool {
        let known: Vec<&EnvVar> = variables.iter().filter(|v| self.is_of(v)).collect();
        let was_secret = known.iter().any(|v| v.secret);
        let becomes_secret = !known.is_empty() && !was_secret && self.secret == Some(true);
        becomes_secret || (was_secret && (self.value.is_some() || self.enabled == Some(false) || self.remove))
    }

    /// Whether it changes what the user had switched off: it takes part again, or it goes.
    pub fn touches_switched_off(&self, variables: &[EnvVar]) -> bool {
        (self.remove || self.enabled == Some(true)) && variables.iter().any(|v| !v.enabled && self.is_of(v))
    }
}

/// The environment as it is after `edits`, to compare with.
pub(crate) fn edited(before: Option<&Environment>, name: &str, edits: &[VariableEdit]) -> Environment {
    let mut after = before.cloned().unwrap_or_else(|| Environment { name: name.to_string(), ..Default::default() });
    edits.iter().for_each(|edit| edit.apply(&mut after.variables));
    after
}

/// What a call of one of the two tools asks for.
pub(crate) struct SetCall {
    pub collection: String,
    pub environment: String,
    pub edits: Vec<VariableEdit>,
}

fn flag(args: &Value, key: &str) -> Result<Option<bool>> {
    match &args[key] {
        Value::Null => Ok(None),
        flag => flag.as_bool().map(Some).ok_or_else(|| anyhow!("\"{key}\" must be true or false")),
    }
}

fn listed_edits(args: &Value) -> Result<Vec<VariableEdit>> {
    let Value::Array(items) = &args["variables"] else { bail!("\"variables\" must be a list") };
    ensure!(!items.is_empty(), "there is nothing to set: \"variables\" is empty");
    ensure!(items.len() <= MAX_VARIABLES_PER_CALL, "these are {} variables; at most {MAX_VARIABLES_PER_CALL} are possible in one call. Split it up", items.len());
    let mut seen = BTreeSet::new();
    let mut edit = |item: &Value| {
        let key = required_str(item, "key")?.trim().to_string();
        ensure!(seen.insert(key.clone()), "\"{key}\" is in the list twice");
        let edit = VariableEdit { key, value: optional_str(item, "value")?.map(String::from), secret: flag(item, "secret")?, enabled: flag(item, "enabled")?, only_enabled: true, remove: flag(item, "remove")? == Some(true) };
        ensure!(!edit.remove || (edit.value.is_none() && edit.secret.is_none() && edit.enabled.is_none()), "\"remove\" stands alone: a variable that goes has no value and no flags");
        Ok(edit)
    };
    items.iter().enumerate().map(|(at, item)| edit(item).with_context(|| format!("variables[{at}]"))).collect()
}

impl SetCall {
    pub fn of(ctx: &ToolContext, tool: &str, args: &Value) -> Result<Self> {
        let collection = required_str(args, "collection")?.to_string();
        if tool == SET_VARIABLES {
            let environment = environment_of_call(ctx, &collection, optional_str(args, "environment")?)?.context("no environment selected: pass the \"environment\" argument")?;
            return Ok(Self { collection, environment, edits: listed_edits(args)? });
        }
        let edit = VariableEdit { key: required_str(args, "key")?.trim().to_string(), value: Some(required_str(args, "value")?.to_string()), secret: flag(args, "secret")?, enabled: None, only_enabled: false, remove: false };
        Ok(Self { collection, environment: required_str(args, "environment")?.trim().to_string(), edits: vec![edit] })
    }
}

#[cfg(test)]
mod tests {
    use super::VariableEdit;
    use crate::environment_store::EnvVar;

    fn edit(value: Option<&str>, secret: Option<bool>, enabled: Option<bool>) -> VariableEdit {
        VariableEdit { key: "a".into(), value: value.map(String::from), secret, enabled, only_enabled: true, remove: false }
    }

    #[test]
    fn a_secret_that_would_be_lost_is_a_replacement() {
        let secret = [EnvVar::new("a", "old-value")];
        let visible = [EnvVar { secret: false, ..EnvVar::new("a", "old-value") }];
        for (edit, of_secret, of_visible) in [
            (edit(Some("new"), None, None), true, false),
            (edit(None, None, Some(false)), true, false),
            (edit(None, Some(true), None), false, true),
            (edit(Some("new"), Some(false), None), true, false),
            (edit(None, None, Some(true)), false, false),
        ] {
            assert_eq!((edit.replaces_secret(&secret), edit.replaces_secret(&visible), edit.replaces_secret(&[])), (of_secret, of_visible, false));
        }
        let removal = VariableEdit { remove: true, ..edit(None, None, None) };
        assert!(removal.replaces_secret(&secret) && !removal.replaces_secret(&visible) && !removal.touches_switched_off(&secret));
    }

    #[test]
    fn an_edit_never_shows_a_secret_and_switches_on_only_when_told() {
        let off = || vec![EnvVar { enabled: false, ..EnvVar::new("a", "old-value") }];
        let mut rows = off();
        edit(Some("new-value"), Some(false), None).apply(&mut rows);
        assert_eq!(rows, [EnvVar { enabled: false, ..EnvVar::new("a", "new-value") }]);
        let on = edit(None, Some(false), Some(true));
        assert!(on.touches_switched_off(&off()));
        let mut rows = off();
        on.apply(&mut rows);
        assert_eq!(rows, [EnvVar::new("a", "old-value")]);
        assert!(!on.touches_switched_off(&rows));
        let mut rows = Vec::new();
        edit(None, None, None).apply(&mut rows);
        assert_eq!(rows, [EnvVar::new("a", "")]);
    }
}
