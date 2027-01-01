//! The fields of a command secret while it is edited, made from the saved definition and read back into one.

use super::CollectionSettingsView;
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use req_core::command_secret::{CommandSecret, Take};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn field(text: impl Into<SharedString>, placeholder: &'static str, window: &mut Window, cx: &mut Context<CollectionSettingsView>) -> Entity<InputState> {
    let text = text.into();
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(placeholder);
        state.set_value(text, window, cx);
        state
    })
}

/// Under one row of the variables table. Dropping it ends its test.
pub(super) struct CommandEditor {
    /// The id of its row.
    pub row: u64,
    pub program: Entity<InputState>,
    pub arguments: Vec<Entity<InputState>>,
    pub folder: Entity<InputState>,
    pub whole_output: bool,
    pub json_path: Entity<InputState>,
    pub keep_minutes: Entity<InputState>,
    pub time_limit: Entity<InputState>,
    pub refresh_on: Entity<InputState>,
    /// What was typed as the program when it was saved or tested, and the file it stands for.
    pub resolved: Option<(String, String)>,
    /// As it was saved or tested: an interpreter runs a script of the project.
    pub interprets_project_file: bool,
    /// What the last button did; `Err` = what went wrong.
    pub notice: Option<Result<SharedString, SharedString>>,
    /// Set while it is saved or tested; stops the test.
    pub busy: Option<Arc<AtomicBool>>,
}

impl Drop for CommandEditor {
    fn drop(&mut self) {
        self.stop();
    }
}

fn number(input: &Entity<InputState>, name: &str, cx: &App) -> anyhow::Result<u32> {
    input.read(cx).value().trim().parse().map_err(|_| anyhow::anyhow!("\"{name}\" must be a whole number"))
}

impl CommandEditor {
    /// `known`: the definition as it is saved.
    pub(super) fn new(row: u64, known: Option<CommandSecret>, window: &mut Window, cx: &mut Context<CollectionSettingsView>) -> Self {
        let resolved = known.as_ref().map(|command| (command.program.clone(), command.resolved.clone()));
        let command = known.unwrap_or_default();
        let interprets_project_file = command.interprets_project_file();
        let (whole_output, json_path) = match command.take {
            Take::Whole => (true, String::new()),
            Take::JsonPath(path) => (false, path),
        };
        let statuses: Vec<String> = command.refresh_on.iter().map(u16::to_string).collect();
        Self {
            row,
            program: field(command.program, "az, or C:\\tools\\token.exe", window, cx),
            arguments: command.arguments.into_iter().map(|argument| field(argument, "Argument", window, cx)).collect(),
            folder: field(command.working_folder.unwrap_or_default(), "An empty folder of the app", window, cx),
            whole_output,
            json_path: field(json_path, "$.accessToken", window, cx),
            keep_minutes: field(command.keep_minutes.to_string(), "50", window, cx),
            time_limit: field(command.time_limit_seconds.to_string(), "30", window, cx),
            refresh_on: field(statuses.join(", "), "Never", window, cx),
            resolved,
            interprets_project_file,
            notice: None,
            busy: None,
        }
    }
    pub(super) fn runs(&self, cx: &App) -> Option<&str> {
        self.resolved.as_ref().filter(|(typed, _)| *typed == *self.program.read(cx).value().trim()).map(|(_, file)| file.as_str())
    }

    pub(super) fn stop(&self) {
        self.busy.iter().for_each(|cancel| cancel.store(true, Ordering::SeqCst));
    }

    pub(super) fn command(&self, cx: &App) -> anyhow::Result<CommandSecret> {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let statuses = text(&self.refresh_on);
        let refresh_on = statuses.split([',', ' ']).filter(|part| !part.is_empty()).map(str::parse).collect::<Result<_, _>>().map_err(|_| anyhow::anyhow!("\"Refresh on\" takes statuses such as 401, 403"))?;
        Ok(CommandSecret {
            program: text(&self.program),
            arguments: self.arguments.iter().map(|input| input.read(cx).value().to_string()).collect(),
            working_folder: Some(text(&self.folder)).filter(|folder| !folder.is_empty()),
            take: if self.whole_output { Take::Whole } else { Take::JsonPath(text(&self.json_path)) },
            keep_minutes: number(&self.keep_minutes, "Keep for", cx)?,
            time_limit_seconds: number(&self.time_limit, "Time limit", cx)?,
            refresh_on,
            ..Default::default()
        })
    }
}
