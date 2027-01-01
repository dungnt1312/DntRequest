//! "Approvals": one list of everything that waits for the user (`req_core::approvals_inbox`) in the open projects.
//! "Review" leads to the place where it is decided; what can be decided from what a row shows has its button here and
//! goes through the same functions, always with the project the row stands under. `AppRoot` places the view and counts
//! the list on its header button.

mod batch_keys;
mod batch_review;
mod capture_review;
mod hook_review;
mod inbox_row;
mod project_inbox;
mod question_review;

use crate::design_tokens::{icon, space, text_size, tokens};
use crate::hook_review_box::HookReviewBox;
use crate::ui::ui_badges::Tone;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_feedback::ui_feedback;
use crate::ui::ui_layout::{SCROLL_GUTTER, page_header, section_title, ui_card};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use crate::workbench::SettingsPart;
use gpui_kit::*;
use req_core::approvals_batch_review::ReviewGroup;
use req_core::approvals_inbox::{PendingItem, PendingKind, WaitingCaptures};
use req_core::item_path::ItemPath;
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::workspace_store::Workspace;
use project_inbox::ProjectInbox;
use std::time::Duration;

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Rows drawn per group; the others follow when these are done.
const MAX_ROWS: usize = 100;

/// "Review" of a row was pressed.
#[derive(Clone)]
pub struct ApprovalsEvent {
    /// The one the row is about.
    pub project: ProjectRef,
    pub place: ReviewPlace,
}

/// Where "Review" leads.
#[derive(Clone)]
pub enum ReviewPlace {
    Captures(ItemPath),
    RequestHooks(ItemPath),
    /// Of a folder, or of the collection itself.
    FolderHooks(ItemPath),
    Request(ItemPath),
    Run(ItemPath, Option<String>),
    CollectionSettings(String, SettingsPart),
    Checks,
    Dashboards,
}

pub struct ApprovalsView {
    /// What waits, per open project.
    projects: Vec<ProjectInbox>,
    /// Captures whose rows are open, and their project. Shown only while its list holds exactly these.
    opened: Option<(ProjectKey, WaitingCaptures)>,
    /// The unanswered question whose text is shown in its row, and its project.
    opened_question: Option<(ProjectKey, u64)>,
    /// The hook whose script is shown in its row, and its project.
    opened_hook: Option<(ProjectKey, Entity<HookReviewBox>, Subscription)>,
    /// Told by `AppRoot` before it is drawn.
    pub width: f32,
    /// "Review all" is open, in place of the list.
    review: Option<batch_review::OpenReview>,
    pub focus: FocusHandle,
    /// A decision is being stored.
    busy: bool,
}

impl EventEmitter<ApprovalsEvent> for ApprovalsView {}

/// Heading and note of the group an item stands in.
fn group_of(item: &PendingItem) -> (&'static str, &'static str) {
    match &item.kind {
        _ if item.allowed.is_some() => ("Allowed by setting", "in effect without your yes, listed for a day; Settings > Permissions"),
        PendingKind::AllowedAction { .. } => ("Done", "without a question"),
        PendingKind::Captures(_) => ("Captures", "a value of an answer that would replace a secret"),
        PendingKind::Hook(_) => ("Hooks", "scripts around a send that you did not write here"),
        PendingKind::HookWrite(_) => ("Variables of hooks", "values that hooks want to keep"),
        PendingKind::CommandLineRun { .. } => ("Command line runs", "\"ReqStudio.exe run\" sends only what you approved"),
        PendingKind::Schedule(_) => ("Schedules", "panels and checks that are paused"),
        PendingKind::ValuePanel(_) => ("Value panels", "a number of your responses that would be collected"),
        PendingKind::BlockedHost { .. } => ("Blocked hosts", "nothing was sent"),
        PendingKind::UnansweredQuestion { .. } => ("Unanswered questions of agents", "the time ran out, so it was not done"),
        PendingKind::Repository { .. } => ("Git repository", "for the marks in the tree"),
    }
}

impl ApprovalsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                if this.update(cx, |this, cx| this.read_if_changed(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self::take_review_keys(cx);
        Self { projects: Vec::new(), opened: None, opened_question: None, opened_hook: None, width: 0., review: None, focus: cx.focus_handle(), busy: false }
    }

    /// For the badge, of all open projects: without the entries that are only there to be known.
    pub fn count(&self) -> usize {
        self.projects.iter().map(|one| one.inbox.decisions()).sum()
    }

    /// Stores a decision about `ws` off the UI thread, then reads its list again. `job` returns what to tell the user.
    fn decide(&mut self, ws: Workspace, job: impl FnOnce(&Workspace) -> anyhow::Result<Option<String>> + Send + 'static, cx: &mut Context<Self>) {
        if self.busy || !self.is_open(&ws) {
            return;
        }
        self.busy = true;
        let decided = ws.clone();
        let task = cx.background_spawn(async move { job(&ws) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Some(done)) => ui_toast::show(Toast::success(done), cx),
                    Ok(None) => {}
                    Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
                }
                this.read(&decided, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// For the groups where many rows may wait for the same small reason.
    fn review_all_button(&self, project: &ProjectInbox, items: &[&PendingItem], cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let first = items.first().filter(|item| item.allowed.is_none())?;
        let group = match first.kind {
            PendingKind::Captures(_) => ReviewGroup::Captures,
            PendingKind::ValuePanel(_) => ReviewGroup::ValuePanels,
            PendingKind::Hook(_) => ReviewGroup::Hooks,
            PendingKind::HookWrite(_) => ReviewGroup::HookWrites,
            _ => return None,
        };
        let id = match group {
            ReviewGroup::Captures => "review-all-captures",
            ReviewGroup::ValuePanels => "review-all-panels",
            ReviewGroup::Hooks => "review-all-hooks",
            ReviewGroup::HookWrites => "review-all-hook-writes",
        };
        let ws = project.workspace.clone();
        let button = ui_button(SharedString::from(format!("{id}-{}", project.key.as_str())), ButtonVariant::Secondary, ButtonSize::Sm, false, self.busy, cx).child(button_icon("check", icon::SM)).child(format!("Review all ({})", items.len()));
        Some(button.on_click(cx.listener(move |this, _, window, cx| {
            window.focus(&this.focus, cx);
            this.open_review(ws.clone(), group, cx);
        })))
    }

    /// One project: what could not be checked, then its groups. Its name stands above them when there are several.
    fn render_project(&self, project: &ProjectInbox, cx: &mut Context<Self>) -> Option<Div> {
        if project.inbox.items.is_empty() && project.inbox.problems.is_empty() {
            return None;
        }
        let name = (self.projects.len() > 1).then(|| div().flex_none().text_size(px(text_size::headline())).font_weight(FontWeight::SEMIBOLD).child(project.label.clone()));
        let problems: Vec<Div> = project.inbox.problems.iter().map(|problem| ui_feedback(Tone::Danger, Some("Could not be checked".into()), problem.clone(), None, cx).flex_none()).collect();
        Some(v_flex().flex_none().gap(space::LG).children(name).children(problems).children(self.render_groups(project, cx)))
    }

    fn render_groups(&self, project: &ProjectInbox, cx: &mut Context<Self>) -> Vec<Div> {
        let mut groups: Vec<((&str, &str), Vec<&PendingItem>)> = Vec::new();
        for item in &project.inbox.items {
            let group = group_of(item);
            match groups.last_mut().filter(|(last, _)| *last == group) {
                Some((_, items)) => items.push(item),
                None => groups.push((group, vec![item])),
            }
        }
        groups
            .into_iter()
            .map(|((title, note), items)| {
                let more = items.len().saturating_sub(MAX_ROWS);
                let more = (more > 0).then(|| div().text_size(px(text_size::caption())).text_color(tokens(cx).text_tertiary).child(format!("and {more} more")));
                let rows: Vec<_> = items.iter().take(MAX_ROWS).map(|item| self.render_item(project, item, cx)).collect();
                // The badge counts what needs a decision; the number of the rest stands in small print.
                let heading = if items.iter().any(|item| item.needs_decision()) { (format!("{title} ({})", items.len()), note.to_string()) } else { (title.to_string(), format!("{} · {note}", items.len())) };
                let title = h_flex().gap(space::LG).items_center().child(section_title(heading.0, Some(heading.1.into()), cx).flex_1().min_w_0()).children(self.review_all_button(project, &items, cx));
                ui_card(cx).flex_none().gap(space::XS).child(title).children(rows).children(more)
            })
            .collect()
    }
}

impl Render for ApprovalsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = tokens(cx);
        self.fit_scripts(cx);
        let projects: Vec<Div> = self.projects.iter().filter_map(|project| self.render_project(project, cx)).collect();
        let empty = projects.is_empty();
        let body = v_flex().id("approvals-list").flex_1().min_h_0().overflow_y_scroll().mr(px(-SCROLL_GUTTER)).pr(px(SCROLL_GUTTER)).gap(space::XXL).children(projects);
        let nothing = v_flex().flex_1().items_center().justify_center().text_color(tk.text_secondary).child(if !self.projects.is_empty() { "Nothing is waiting for you." } else { "No workspace is open." });
        v_flex()
            .id("approvals")
            .track_focus(&self.focus)
            .size_full()
            .bg(tk.canvas)
            .p(space::LG)
            .gap(space::LG)
            .map(|d| match self.render_review(cx) {
                Some(review) => d.child(review),
                None => d
                    .child(page_header("Approvals", Some("What waits for your yes, what was refused while you were away, and what a setting allowed. Only you can decide here.".into()), cx))
                    .child(if empty { nothing.into_any_element() } else { body.into_any_element() }),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::group_of;
    use req_core::approvals_inbox::{PendingItem, PendingKind};

    #[test]
    fn a_blocked_host_and_an_unanswered_question_are_told_apart() {
        let row = |kind| PendingItem { kind, what: String::new(), place: String::new(), why: String::new(), at_ms: None, times: 1, allowed: None };
        let blocked = row(PendingKind::BlockedHost { id: 1, collection: None, request: None, allow: None });
        let unanswered = row(PendingKind::UnansweredQuestion { id: 1, item: None, folder: false, question: None });
        assert_ne!(group_of(&blocked), group_of(&unanswered));
    }
}
