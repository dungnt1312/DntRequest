//! Which project the chat works in. A conversation belongs to a project from its first question on; before
//! that it follows the focused panel. A turn takes environment and open request from one panel, once, at its start: the
//! focused one if it shows the project, else the first that does. What other projects show never gets in. Typed text may
//! still hold something of them: `chat_composer_projects` says whose secrets are hidden.

use super::ChatSidebar;
use crate::ai_ready_gate::set_chat_project;
use crate::open_projects::label_of;
use crate::ui::ui_toast::{self, Toast};
use crate::workbench::Workbench;
use anyhow::{Context as _, Result, bail};
use gpui_kit::*;
use req_core::api_tool_registry::ToolContext;
use req_core::chat_composer_projects::{projects_to_hide, secrets_of_projects};
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;

/// The panels of the window, told by `AppRoot`.
#[derive(Default)]
pub(super) struct ChatPanels {
    list: Vec<WeakEntity<Workbench>>,
    focused: Option<WeakEntity<Workbench>>,
    /// What they showed when this was told: a closed panel cannot be asked any more.
    projects: Vec<Workspace>,
}

fn key_of(workspace: Option<&Workspace>) -> Option<ProjectKey> {
    workspace.map(ProjectKey::of)
}

fn shows(panel: &Entity<Workbench>, project: Option<&ProjectKey>, cx: &App) -> bool {
    key_of(panel.read(cx).workspace().as_ref()).as_ref() == project
}

/// The project a saved chat goes on in. An older one does not say which it was about: the focused one.
pub(super) fn project_of_saved(saved: Option<&ProjectKey>, open: &[Workspace], focused: Option<Workspace>) -> std::result::Result<Option<Workspace>, String> {
    let Some(key) = saved else { return Ok(focused) };
    let found = open.iter().find(|ws| ProjectKey::of(ws) == *key).cloned();
    // The key has no capital letters; it is all that is known of a project that is not open.
    found.map(Some).ok_or_else(|| crate::open_projects::project_name(std::path::Path::new(key.as_str())))
}


impl ChatSidebar {
    /// Nothing is cleared but what an unsent question had attached from another project.
    pub fn set_panels(&mut self, panels: &[Entity<Workbench>], focused: &Entity<Workbench>, cx: &mut Context<Self>) {
        // Before the old ones are gone: what stands in the composer may be of a project that was just closed.
        self.note_composer_projects(cx);
        let projects = panels.iter().filter_map(|panel| panel.read(cx).workspace()).collect();
        self.panels = ChatPanels { list: panels.iter().map(Entity::downgrade).collect(), focused: Some(focused.downgrade()), projects };
        self.follow_focused_panel(cx);
        cx.notify();
    }

    /// For a conversation without a question; any other stays where it is.
    pub(super) fn follow_focused_panel(&mut self, cx: &mut Context<Self>) {
        let workspace = self.focused_panel().and_then(|panel| panel.read(cx).workspace());
        if self.conversation.follow(workspace) {
            self.picker = None;
        }
        self.tell_panels(cx);
    }

    fn composer_is_empty(&self, cx: &App) -> bool {
        self.input.read(cx).value().is_empty() && self.conversation.attachments.is_empty() && self.conversation.chips.is_empty()
    }

    /// Call when the composer or what the panels show changes.
    pub(super) fn note_composer_projects(&mut self, cx: &App) {
        if !self.composer_is_empty(cx) {
            self.typed_in.note(&self.panels.projects);
        }
    }

    /// For a new chat: the way out when a project whose text was typed here cannot be read any more.
    pub(super) fn forget_composer_projects(&mut self, cx: &App) {
        if self.composer_is_empty(cx) {
            self.typed_in.forget();
        }
    }

    /// Their AI buttons are off while the chat works in another project.
    pub(super) fn tell_panels(&self, cx: &mut App) {
        let project = self.conversation.workspace().filter(|_| self.conversation.is_pinned());
        let project = project.map(|ws| (ProjectKey::of(ws), label_of(&ProjectKey::of(ws), cx)));
        set_chat_project(project, cx);
    }

    pub(super) fn focused_panel(&self) -> Option<Entity<Workbench>> {
        self.panels.focused.as_ref()?.upgrade()
    }

    fn open_panels(&self) -> impl Iterator<Item = Entity<Workbench>> {
        self.panels.list.iter().filter_map(WeakEntity::upgrade)
    }

    /// `None` when no panel shows the project of this conversation.
    pub(super) fn panel(&self, cx: &App) -> Option<Entity<Workbench>> {
        let project = self.project_key();
        self.focused_panel().into_iter().chain(self.open_panels()).find(|panel| shows(panel, project.as_ref(), cx))
    }

    /// The focused panel, unless it shows another project than the chat's.
    pub(super) fn focused_panel_of_project(&self, cx: &App) -> Option<Entity<Workbench>> {
        self.focused_panel().filter(|panel| shows(panel, self.project_key().as_ref(), cx))
    }

    /// `None` = a chat without a project, as its folder could not be opened.
    pub(crate) fn project_key(&self) -> Option<ProjectKey> {
        key_of(self.conversation.workspace())
    }

    /// The chat's project while a panel shows it.
    pub(super) fn workspace(&self, cx: &App) -> Option<Workspace> {
        self.panel(cx)?.read(cx).workspace()
    }

    /// `workspace`, or a note on what to open; `purpose` as in "Open project shop to apply this change".
    pub(super) fn open_workspace(&self, purpose: &str, cx: &mut App) -> Option<Workspace> {
        let workspace = self.workspace(cx);
        if workspace.is_none() {
            ui_toast::show(Toast::error(format!("Open project {} to {purpose}", self.project_label(cx))), cx);
        }
        workspace
    }

    pub(super) fn project_of_saved(&self, saved: Option<&ProjectKey>, cx: &App) -> std::result::Result<Option<Workspace>, String> {
        let open: Vec<Workspace> = self.open_panels().filter_map(|panel| panel.read(cx).workspace()).collect();
        project_of_saved(saved, &open, self.focused_panel().and_then(|panel| panel.read(cx).workspace()))
    }

    pub(super) fn project_label(&self, cx: &App) -> String {
        label(self.conversation.workspace(), cx)
    }

    /// The projects whose secrets the next turn hides, in everything it sends.
    pub(super) fn projects_to_hide(&self, cx: &App) -> Vec<Workspace> {
        let open: Vec<Workspace> = self.open_panels().filter_map(|panel| panel.read(cx).workspace()).collect();
        projects_to_hide(self.conversation.workspace(), &open, &self.typed_in)
    }

    /// The question with what is attached to it, and the typed text to show: both as they may leave. They are
    /// kept that way, for later turns send them again when fewer projects may be open.
    pub(super) fn question_to_send(&self, text: &str, projects: &[Workspace], ctx: Option<&ToolContext>, cx: &App) -> Result<(String, String)> {
        let secrets = secrets_of_projects(projects).context("this message was not sent")?;
        Ok((secrets.mask(&self.question_with_context(text, ctx, cx)?), secrets.mask(text)))
    }

    pub(super) fn ensure_project_is_open(&self, cx: &App) -> Result<()> {
        match (self.panel(cx), self.project_key()) {
            (Some(_), _) => Ok(()),
            (None, Some(_)) => bail!("Open project {} to continue this chat", self.project_label(cx)),
            (None, None) => bail!("This chat has no project. Start a new chat"),
        }
    }
}

pub(super) fn label(workspace: Option<&Workspace>, cx: &App) -> String {
    workspace.map_or_else(|| "no project".into(), |ws| label_of(&ProjectKey::of(ws), cx))
}

#[cfg(test)]
mod tests {
    use super::project_of_saved;
    use req_core::chat_history_store::{Conversation, masked_for_disk};
    use req_core::project_ref::ProjectKey;
    use req_core::workspace_store::Workspace;

    #[test]
    fn a_saved_chat_remembers_its_project() {
        let dir = std::env::temp_dir().join(format!("req-chat-saved-{}", std::process::id()));
        let open = |name: &str| Workspace::open(dir.join(name)).unwrap().with_data_dir(dir.join("data"));
        let (shop, billing) = (open("Shop"), open("billing"));
        let chat = Conversation { project: Some(ProjectKey::of(&shop)), ..Default::default() };
        let text = serde_json::to_string(&masked_for_disk(chat, &Default::default())).unwrap();
        let saved: Conversation = serde_json::from_str(&text).unwrap();
        let root = |found: Result<Option<Workspace>, String>| found.map(|ws| ws.map(|ws| ws.root().to_path_buf()));
        let both = [billing.clone(), shop.clone()];
        assert_eq!(root(project_of_saved(saved.project.as_ref(), &both, Some(billing.clone()))), Ok(Some(shop.root().to_path_buf())));
        // Never in the project that happens to be open.
        assert_eq!(root(project_of_saved(saved.project.as_ref(), &both[..1], Some(billing.clone()))), Err("shop".into()));

        // One from before this version goes on where the user is.
        let old: Conversation = serde_json::from_str(r#"{"id":"1","title":"t","updated_ms":1,"messages":[],"entries":[]}"#).unwrap();
        assert_eq!(root(project_of_saved(old.project.as_ref(), &both, Some(billing.clone()))), Ok(Some(billing.root().to_path_buf())));
        let _ = std::fs::remove_dir_all(&dir);
    }

}