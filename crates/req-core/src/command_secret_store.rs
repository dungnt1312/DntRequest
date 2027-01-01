//! The definitions of command secrets, in the vault of their collection. The environment file says only that a variable
//! gets its value from a command, so a project that came with git or as a zip brings none. What changes, tests or
//! forgets a definition is for the collection settings only: a click there is the approval, and no tool has any of it.

use crate::captured_values::{Keeper, Place};
use crate::chat_outbound_redaction::workspace_secrets;
use crate::collection_environment_store::CollectionEnvironments;
use crate::command_secret::{CommandFailure, CommandSecret};
use crate::command_secret_cache::{CommandKey, drop_all, forget};
use crate::command_secret_program::prepare_command;
use crate::command_secret_runner::run_command;
use crate::environment_store::{EnvVar, VariableSource};
use crate::name_match::fold;
use crate::secret_vault::TrustedEnvironment;
use crate::trusted_collection_store::TrustedCollection;
use crate::variable_substitution::{ensure_own_name, ensure_variable_name};
use anyhow::{Context, Result, anyhow, ensure};
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

impl TrustedCollection {
    pub(crate) fn command_key(&self, environment: &str, name: &str) -> CommandKey {
        CommandKey { project: self.project().to_string(), collection: self.id().to_string(), environment: fold(environment), name: name.trim().to_string() }
    }

    pub(crate) fn command(&self, environment: &str, name: &str) -> Option<CommandSecret> {
        self.commands(environment).remove(name.trim())
    }

    /// The commands of `environment`, or of every one, were changed: their values are void.
    pub(crate) fn drop_command_values(&self, environment: &str, name: Option<&str>) {
        let place = self.command_key(environment, name.unwrap_or_default());
        drop_all(|key| (&key.project, &key.collection, &key.environment) == (&place.project, &place.collection, &place.environment) && (name.is_none() || key.name == place.name));
    }
}

/// A definition of a backup. It names no file to start, so it does not run (`CommandError::NotSet`) until the user has
/// looked at it in the collection settings and saved it there.
pub(crate) fn put_unconfirmed(trusted: &mut TrustedEnvironment, name: &str, command: CommandSecret) {
    trusted.commands.insert(name.to_string(), CommandSecret { resolved: String::new(), pinned: Default::default(), ..command });
    // As `CollectionEnvironments::write` leaves it: a row the environment file does not have is shown by this.
    trusted.secrets.insert(name.to_string(), String::new());
}

/// What the user learns from "Test": never the value.
pub struct TestedCommand {
    pub characters: usize,
    /// The file that ran.
    pub program: String,
    /// See `CommandSecret::interprets_project_file`.
    pub interprets_project_file: bool,
}

impl CollectionEnvironments {
    /// The definition of a variable, for the user's own screen.
    pub fn command_of(&self, environment: &str, name: &str) -> Result<Option<CommandSecret>> {
        Ok(self.trusted.current()?.environment(environment).commands.remove(name.trim()))
    }

    /// Names of the variables this computer has a command for.
    pub fn commands_set(&self, environment: &str) -> Result<BTreeSet<String>> {
        Ok(self.trusted.current()?.environment(environment).commands.into_keys().collect())
    }

    /// From now on the variable gets its value from `command`; the value it had is removed.
    pub fn save_command(&self, environment: &str, name: &str, command: CommandSecret) -> Result<()> {
        let name = name.trim();
        ensure!(!name.is_empty(), "give the variable a name first");
        ensure_own_name(name)?;
        ensure_variable_name(name)?;
        let command = prepare_command(command, &self.workspace)?;
        let _guard = self.lock()?;
        let mut env = self.load(environment)?;
        // It may still stand in an answer that comes later.
        for old in env.variables.iter().filter(|v| v.key.trim() == name && v.secret && !v.value.is_empty()) {
            self.keeper(Keeper::Replaced).keep_value(name, &old.value);
        }
        if !env.variables.iter().any(|v| v.key.trim() == name) {
            env.variables.push(EnvVar::new(name, ""));
        }
        env.variables.iter_mut().filter(|v| v.key.trim() == name).for_each(EnvVar::take_from_command);
        self.trusted.update(|data| {
            data.environment_mut(&env.name).commands.insert(name.to_string(), command);
        })?;
        self.write(&env, None)?;
        self.trusted.drop_command_values(&env.name, Some(name));
        Ok(())
    }

    /// The variable becomes an ordinary secret without a value.
    pub fn delete_command(&self, environment: &str, name: &str) -> Result<()> {
        let _guard = self.lock()?;
        let mut env = self.load(environment)?;
        env.variables.iter_mut().filter(|v| v.key.trim() == name.trim()).for_each(|v| v.source = VariableSource::Value);
        self.write(&env, None)
    }

    /// For an environment the user duplicated.
    pub fn copy_commands(&self, from: &str, to: &str) -> Result<()> {
        let _guard = self.lock()?;
        let commands = self.trusted.current()?.environment(from).commands;
        self.trusted.update(|data| data.environment_mut(to).commands = commands)?;
        self.trusted.drop_command_values(to, None);
        Ok(())
    }

    /// Runs `command`, saved or not, once. The value is not kept for sends, only hidden everywhere; after a restart too
    /// when the variable has a saved command.
    pub fn test_command(&self, environment: &str, name: &str, command: CommandSecret, cancel: &AtomicBool) -> Result<TestedCommand> {
        let command = prepare_command(command, &self.workspace)?;
        let value = run_command(&command, &self.workspace, cancel).map_err(|failure| self.shown(&failure, name))?;
        self.keeper(Keeper::Command).keep_value(name.trim(), &value);
        self.trusted.remember_command_value(environment, name.trim(), &value)?;
        Ok(TestedCommand { characters: value.chars().count(), interprets_project_file: command.interprets_project_file(), program: command.resolved })
    }

    fn shown(&self, failure: &CommandFailure, name: &str) -> anyhow::Error {
        match workspace_secrets(&self.workspace) {
            Ok(secrets) => anyhow!("{}", secrets.mask(&failure.text_for_user(name))),
            Err(_) => anyhow!("{}", failure.public_text(name)),
        }
    }

    /// The next send runs the command again.
    pub fn forget_command(&self, environment: &str, name: &str) -> Result<()> {
        let environment = self.find(environment)?.context("the environment is gone")?;
        forget(&self.trusted.command_key(&environment, name));
        Ok(())
    }

    fn keeper(&self, keeper: Keeper) -> Place<'_> {
        Place { ws: &self.workspace, collection: Some(&self.collection), keeper }
    }
}
