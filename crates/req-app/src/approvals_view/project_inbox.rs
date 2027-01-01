//! What waits in one open project, and when it was read last; and keeping the list of them in step with the open projects.

use super::ApprovalsView;
use crate::open_projects::OpenProject;
use gpui_kit::*;
use req_core::approvals_inbox::{Inbox, read_inbox, records_changed_at};
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::{Workspace, change_counter};
use std::time::{Duration, Instant, SystemTime};

/// Also without a sign of a change: files can be edited outside the app.
const READ_EVERY: Duration = Duration::from_secs(30);

pub(super) struct ProjectInbox {
    pub key: ProjectKey,
    pub workspace: Workspace,
    /// What the user calls it.
    pub label: String,
    pub inbox: Inbox,
    seen: Option<(u64, Option<SystemTime>)>,
    read_at: Option<Instant>,
}

impl ProjectInbox {
    pub fn new(open: OpenProject) -> Self {
        Self { key: open.key(), workspace: open.workspace, label: open.label, inbox: Inbox::default(), seen: None, read_at: None }
    }

    /// Its label changes when a project with the same name is opened beside it.
    pub fn called(self, label: String) -> Self {
        Self { label, ..self }
    }

    fn state(&self) -> (u64, Option<SystemTime>) {
        (change_counter(), records_changed_at(&self.workspace))
    }

    pub fn is_due(&self) -> bool {
        self.read_at.is_none_or(|at| at.elapsed() >= READ_EVERY) || self.seen != Some(self.state())
    }

    /// Call before reading: what changes meanwhile is read once more.
    pub fn note_read(&mut self) {
        self.seen = Some(self.state());
        self.read_at = Some(Instant::now());
    }
}

impl ApprovalsView {
    /// The open projects. What is known about those that stay is kept.
    pub(crate) fn set_projects(&mut self, open: Vec<OpenProject>, cx: &mut Context<Self>) {
        if self.projects.len() == open.len() && self.projects.iter().zip(&open).all(|(known, one)| known.key == one.key() && known.label == one.label) {
            return;
        }
        let mut known = std::mem::take(&mut self.projects);
        self.projects = open
            .into_iter()
            .map(|one| match known.iter().position(|old| old.key == one.key()) {
                Some(at) => known.swap_remove(at).called(one.label),
                None => ProjectInbox::new(one),
            })
            .collect();
        // What is left belongs to projects nobody shows any more.
        let left = |key: &ProjectKey| known.iter().any(|old| old.key == *key);
        self.opened = self.opened.take().filter(|(key, _)| !left(key));
        self.opened_question = self.opened_question.take().filter(|(key, _)| !left(key));
        self.opened_hook = self.opened_hook.take().filter(|(key, ..)| !left(key));
        self.review = self.review.take().filter(|review| !left(&ProjectKey::of(review.workspace())));
        self.read_if_changed(cx);
        cx.notify();
    }

    pub(super) fn is_open(&self, ws: &Workspace) -> bool {
        self.projects.iter().any(|one| one.key == ProjectKey::of(ws))
    }

    /// The project's name, when there is more than one to tell apart.
    pub(super) fn label_of(&self, ws: &Workspace) -> Option<&str> {
        let key = ProjectKey::of(ws);
        self.projects.iter().find(|one| one.key == key && self.projects.len() > 1).map(|one| one.label.as_str())
    }

    pub(super) fn read_if_changed(&mut self, cx: &mut Context<Self>) {
        let due: Vec<Workspace> = self.projects.iter().filter(|one| one.is_due()).map(|one| one.workspace.clone()).collect();
        due.iter().for_each(|ws| self.read(ws, cx));
    }

    pub(super) fn read(&mut self, ws: &Workspace, cx: &mut Context<Self>) {
        let key = ProjectKey::of(ws);
        let Some(project) = self.projects.iter_mut().find(|one| one.key == key) else { return };
        project.note_read();
        let read = ws.clone();
        let log = crate::request_log_service::handle(cx);
        let task = cx.background_spawn(async move { read_inbox(&read, log.log().as_deref()) });
        cx.spawn(async move |this, cx| {
            let inbox = task.await;
            this.update(cx, |this, cx| {
                if let Some(project) = this.projects.iter_mut().find(|one| one.key == key && one.inbox != inbox) {
                    project.inbox = inbox;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}
