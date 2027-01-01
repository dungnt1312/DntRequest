//! Partial writes of an environment: the variables agents may set (never loosening
//! anything), and the user's editor save, which keeps what somebody else wrote meanwhile.

use crate::captured_values::forget_fields_of_removed;
use crate::collection_environment_store::CollectionEnvironments;
use crate::default_environment_choice::default_to_first_environment;
use crate::environment_store::{EnvVar, VariableSource, checked_name};
use crate::secret_mask::MIN_MASKED_SECRET;
use crate::variable_edit::VariableEdit;
use crate::variable_substitution::{ensure_own_name, ensure_variable_name};
use anyhow::{Context, Result, ensure};

fn has_command(rows: &[EnvVar], key: &str) -> bool {
    rows.iter().any(|v| v.source == VariableSource::Command && v.key.trim() == key.trim())
}

/// `rows` begins with those the user edited. Which of them get their value from a command is what `current` says, not
/// the editor: that is changed with `save_command` only. Returns the commands that got another name with their row.
fn follow_commands(base: &[EnvVar], edited: usize, current: &[EnvVar], rows: &mut [EnvVar]) -> Result<Vec<(String, String)>> {
    let names: Vec<String> = rows.iter().map(|v| v.key.trim().to_string()).collect();
    let mut moved = Vec::new();
    for (at, row) in rows[..edited].iter_mut().enumerate() {
        let key = &names[at];
        let old = base.get(at).filter(|_| base.len() == edited).map(|v| v.key.trim()).filter(|old| has_command(current, old) && !names.iter().any(|name| name == old));
        row.source = VariableSource::Value;
        if has_command(current, key) {
            ensure!(row.value.is_empty(), "\"{key}\" gets its value from a command");
            row.take_from_command();
        } else if let Some(old) = old {
            ensure!(!key.is_empty(), "\"{old}\" gets its value from a command, so it needs a name");
            ensure_own_name(key)?;
            row.take_from_command();
            moved.push((old.to_string(), key.clone()));
        }
    }
    Ok(moved)
}

/// The user's `edited` rows on top of `current`: a row the user did not touch since `base`
/// follows the disk, and a name added on disk meanwhile is kept.
fn merge_edits(base: &[EnvVar], edited: &[EnvVar], current: &[EnvVar]) -> Vec<EnvVar> {
    let named = |rows: &[EnvVar], key: &str| rows.iter().find(|v| v.key.trim() == key).cloned();
    let mut merged: Vec<EnvVar> = edited
        .iter()
        .map(|row| {
            let key = row.key.trim();
            match (named(base, key), named(current, key)) {
                (Some(before), Some(now)) if before == *row => now,
                _ => row.clone(),
            }
        })
        .collect();
    let added = current.iter().filter(|v| named(base, v.key.trim()).is_none() && named(edited, v.key.trim()).is_none());
    merged.extend(added.cloned());
    merged
}

/// Refuses a value that could not be recognised in a response or a log. An empty one is "not
/// filled in yet".
pub(crate) fn ensure_protectable(key: &str, value: &str) -> Result<()> {
    let length = value.chars().count();
    ensure!(
        length == 0 || length >= MIN_MASKED_SECRET,
        "the value of \"{key}\" is too short to protect as a secret (minimum {MIN_MASKED_SECRET} characters): use a longer one, or make the variable visible"
    );
    Ok(())
}

/// `edit` as an agent may make it, or why not: for an environment that is stored and for one the chat has only staged.
/// When it fails, nothing of `variables` has changed.
pub(crate) fn apply_checked(variables: &mut Vec<EnvVar>, edit: &VariableEdit) -> Result<()> {
    let key = edit.key.as_str();
    ensure!(!key.is_empty(), "the variable name is empty");
    ensure_own_name(key)?;
    ensure!(!has_command(variables, key), "variable \"{key}\" gets its value from a command on the user's computer; only the user can change that, in the app");
    let known = variables.iter().any(|v| edit.is_of(v));
    if edit.remove {
        ensure!(known, "there is no variable \"{key}\" to remove");
        edit.apply(variables);
        return Ok(());
    }
    ensure!(
        !(edit.secret == Some(false) && variables.iter().any(|v| v.secret && edit.is_of(v))),
        "variable \"{key}\" is secret; only the user can turn that off, in the app"
    );
    let stays_off = edit.enabled != Some(true) && variables.iter().any(|v| !v.enabled && edit.is_of(v));
    ensure!(!(edit.only_enabled && stays_off), "variable \"{key}\" is switched off: pass \"enabled\": true to switch it on again, which the user is asked about");
    if !known {
        ensure_variable_name(key)?;
    }
    let mut after = variables.clone();
    edit.apply(&mut after);
    for variable in after.iter().filter(|v| v.secret && edit.is_of(v)) {
        ensure!(variable.value != format!("{{{{{key}}}}}"), "{{{{{key}}}}} is how the secret is shown, not its value");
        ensure_protectable(key, &variable.value)?;
    }
    *variables = after;
    Ok(())
}

impl CollectionEnvironments {
    /// Saves the variables the user edited, given the rows the editor was loaded with. It never
    /// touches `production` or the policy. Returns the rows written.
    pub fn save_edits(&self, name: &str, base: &[EnvVar], edited: Vec<EnvVar>) -> Result<Vec<EnvVar>> {
        let name = checked_name(name)?;
        let name = self.find(&name)?.with_context(|| format!("environment not found: {name}"))?;
        let _guard = self.lock()?;
        let current = self.merged(&name, self.read(&name)?)?;
        let mut variables = merge_edits(base, &edited, &current.variables);
        let moved = follow_commands(base, edited.len(), &current.variables, &mut variables)?;
        // Rows of older versions may stay until they are edited.
        for var in variables.iter().filter(|v| !v.key.trim().is_empty() && !current.variables.iter().any(|c| c.key.trim() == v.key.trim())) {
            ensure_variable_name(var.key.trim())?;
        }
        for var in variables.iter().filter(|v| v.secret && !current.variables.iter().any(|c| c.secret && c.key == v.key && c.value == v.value)) {
            ensure_protectable(var.key.trim(), &var.value)?;
        }
        if !moved.is_empty() {
            self.trusted.update(|data| {
                let trusted = data.environment_mut(&name);
                let (commands, values) = (&mut trusted.commands, &mut trusted.command_values_to_hide);
                for (old, new) in moved {
                    commands.get(&old).cloned().into_iter().for_each(|command| drop(commands.insert(new.clone(), command)));
                    let seen = values.get(&old).cloned().unwrap_or_default();
                    values.entry(new).or_default().extend(seen);
                }
            })?;
        }
        self.write(&crate::environment_store::Environment { variables: variables.clone(), ..current }, None)?;
        let row = |rows: &[EnvVar], key: &str| rows.iter().find(|v| v.key.trim() == key).cloned();
        // Only what the user did with this save: an agent may have made the visible row of that name.
        let ended = base.iter().chain(&edited).map(|v| v.key.trim()).filter(|key| row(&edited, key).is_none_or(|now| !now.secret && row(base, key).as_ref() != Some(&now)));
        forget_fields_of_removed(&self.trusted, &ended.map(String::from).collect::<Vec<_>>())?;
        Ok(variables)
    }

    /// Its variables as far as this computer knows them; of one whose file is gone, what the vault has.
    pub(crate) fn known_variables(&self, environment: &str) -> Result<Vec<EnvVar>> {
        let name = self.find(environment)?;
        let variables = name.as_ref().map(|name| self.read(name)).transpose()?.unwrap_or_default();
        Ok(self.merged(name.as_deref().unwrap_or(environment.trim()), variables)?.variables)
    }

    /// Whether `key` is a secret of `environment`, also when the workspace file no longer says so.
    pub fn is_secret(&self, environment: &str, key: &str) -> Result<bool> {
        Ok(self.known_variables(environment)?.iter().any(|v| v.secret && v.key.trim() == key.trim()))
    }

    /// Whether `key` gets its value from a command, set on this computer or not.
    pub(crate) fn is_from_command(&self, environment: &str, key: &str) -> Result<bool> {
        Ok(has_command(&self.known_variables(environment)?, key))
    }

    /// The only write an agent has: `edits` of the variables of one environment, all or none. It cannot change
    /// `production` or the policy, or turn `secret` off. New variables are secret unless said otherwise. Returns the listed
    /// environment name and whether it was created; the first one of a collection is its default from then on.
    /// Replacing a secret (`VariableEdit::replaces_secret`), or touching what the user switched off
    /// (`touches_switched_off`), is for the caller to confirm with the user.
    pub(crate) fn set_variables(&self, environment: &str, edits: &[VariableEdit]) -> Result<(String, bool)> {
        let _guard = self.lock()?;
        let existing = self.find(environment)?;
        let created = existing.is_none();
        let name = match existing {
            Some(name) => name,
            None => checked_name(environment)?,
        };
        let variables = if created { Vec::new() } else { self.read(&name)? };
        let mut env = self.merged(&name, variables)?;
        edits.iter().try_for_each(|edit| apply_checked(&mut env.variables, edit))?;
        self.write(&env, None)?;
        if created {
            default_to_first_environment(&self.workspace, &self.collection, &name)?;
        }
        Ok((name, created))
    }

    /// `set_variables` for one of them. One that is switched off gets the value and stays off.
    pub fn set_variable(&self, environment: &str, key: &str, value: &str, secret: Option<bool>) -> Result<(String, bool)> {
        self.set_variables(environment, &[VariableEdit { key: key.trim().to_string(), value: Some(value.to_string()), secret, enabled: None, only_enabled: false, remove: false }])
    }
}
