//! One row of the Approvals list: what, where, why, and its buttons.

use super::project_inbox::ProjectInbox;
use super::{ApprovalsEvent, ApprovalsView, ReviewPlace};
use crate::design_tokens::{icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_layout::time_ago;
use crate::workbench::SettingsPart;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use crate::send_question_queue::host_allower;
use req_core::approvals_inbox::{PendingItem, PendingKind, confirm_shown_value_panel, dismiss, revoke_let_through};
use req_core::hook_write_approvals::confirm_shown_write;
use req_core::project_ref::{ProjectKey, ProjectRef};
use req_core::schedule_runner::JobId;
use std::hash::{DefaultHasher, Hash, Hasher};

/// With less room beside them, the buttons go below the text.
const TEXT_MIN_W: f32 = 300.;

/// Made from the project and the whole row: when the list moves under the pointer, a press on one row never becomes a
/// click on another.
fn button_id(action: &str, project: &ProjectKey, item: &PendingItem) -> SharedString {
    let mut hasher = DefaultHasher::new();
    project.hash(&mut hasher);
    format!("{item:?}").hash(&mut hasher);
    format!("approval-{action}-{:x}", hasher.finish()).into()
}

/// Where the row is decided or explained; `None` = there is no such place.
fn review_of(kind: &PendingKind) -> Option<ReviewPlace> {
    Some(match kind {
        PendingKind::Captures(waiting) => ReviewPlace::Captures(waiting.path.clone()),
        PendingKind::Hook(hook) if hook.is_request() => ReviewPlace::RequestHooks(hook.item.clone()),
        PendingKind::Hook(hook) => ReviewPlace::FolderHooks(hook.item.clone()),
        PendingKind::HookWrite(write) if write.place.is_request() => ReviewPlace::RequestHooks(write.item.clone()),
        PendingKind::HookWrite(write) => ReviewPlace::FolderHooks(write.item.clone()),
        PendingKind::CommandLineRun { folder, environment, .. } => ReviewPlace::Run(folder.clone(), environment.clone()),
        PendingKind::Schedule(JobId::Panel(_)) | PendingKind::ValuePanel(_) => ReviewPlace::Dashboards,
        PendingKind::Schedule(_) => ReviewPlace::Checks,
        PendingKind::BlockedHost { collection, .. } => ReviewPlace::CollectionSettings(collection.clone()?, SettingsPart::Access),
        PendingKind::UnansweredQuestion { item, folder: true, .. } => ReviewPlace::Run(item.clone()?, None),
        PendingKind::UnansweredQuestion { item, .. } => ReviewPlace::Request(item.clone()?),
        PendingKind::AllowedAction { .. } => return None,
        PendingKind::Repository { collection, .. } => ReviewPlace::CollectionSettings(collection.clone()?, SettingsPart::General),
    })
}

fn when(item: &PendingItem) -> Option<String> {
    let last = time_ago(item.at_ms?);
    Some(if item.times > 1 { format!("{} times, last {last}", item.times) } else { last })
}

/// An item and the project it is about.
pub(super) type Row<'a> = (&'a ProjectInbox, &'a PendingItem);

impl ApprovalsView {
    pub(super) fn button(&self, action: &str, (project, item): Row, icon: &'static str, label: impl Into<SharedString>, variant: ButtonVariant, cx: &App) -> Stateful<Div> {
        ui_button(button_id(action, &project.key, item), variant, ButtonSize::Sm, false, self.busy, cx).child(button_icon(icon, icon::SM)).child(label.into())
    }

    /// The approval that exists for the row, where the row itself (or the question that follows) shows all
    /// one has to know.
    fn render_action(&self, row: Row, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (project, item) = row;
        let ws = project.workspace.clone();
        Some(match &item.kind {
            // In effect already: "Revoke" is what there is to decide, and what it is can be looked at.
            kind if item.allowed.is_some() && !matches!(kind, PendingKind::Captures(_) | PendingKind::Hook(_)) => return None,
            PendingKind::Captures(waiting) => {
                let waiting = (project.key.clone(), waiting.clone());
                let open = self.opened.as_ref() == Some(&waiting);
                let (icon, label) = if open { ("chevron-up", "Hide captures") } else { ("chevron-down", "Show captures") };
                self.button("captures", row, icon, label, ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.opened = if open { None } else { Some(waiting.clone()) };
                    cx.notify();
                }))
            }
            // Its button stands below the script, once that was read.
            PendingKind::Hook(hook) => {
                let (hook, key) = (hook.clone(), project.key.clone());
                let open = self.shown_hook(&project.key, &hook, cx).is_some();
                let (icon, label) = if open { ("chevron-up", "Hide script") } else { ("chevron-down", "Show script") };
                self.button("hook", row, icon, label, ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| this.open_hook(key.clone(), ws.clone(), if open { None } else { Some(hook.clone()) }, cx)))
            }
            PendingKind::HookWrite(write) => {
                let write = write.clone();
                self.button("confirm-write", row, "check", "Confirm", ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| {
                    let write = write.clone();
                    let done = format!("Confirmed: {}. The next send stores the value.", write.title());
                    this.decide(ws.clone(), move |ws| confirm_shown_write(ws, &write).map(|()| Some(done)), cx);
                }))
            }
            PendingKind::CommandLineRun { folder, environment, .. } => self.approve_button(row, JobId::CommandLine { path: folder.as_str().to_string(), environment: environment.clone() }, cx),
            PendingKind::Schedule(job) => self.approve_button(row, job.clone(), cx),
            PendingKind::ValuePanel(panel) => {
                let panel = panel.clone();
                self.button("confirm-panel", row, "check", "Confirm", ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| {
                    let panel = panel.clone();
                    this.decide(ws.clone(), move |ws| confirm_shown_value_panel(ws, &panel).map(|()| Some(format!("Panel {} collects from now on.", panel.id.name))), cx);
                }))
            }
            PendingKind::BlockedHost { allow: Some(host), .. } => {
                let host = host.clone();
                self.button("allow", row, "plus", "Allow host…", ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| {
                    let (host, allow) = (host.clone(), host_allower(cx));
                    this.decide(ws.clone(), move |ws| Ok(allow(ws, &host)?.then(|| format!("{} is an allowed host of {} now.", host.entry, host.collection))), cx);
                }))
            }
            PendingKind::UnansweredQuestion { id, question: Some(_), .. } => self.question_button(row, *id, cx),
            PendingKind::BlockedHost { .. } | PendingKind::UnansweredQuestion { .. } | PendingKind::AllowedAction { .. } | PendingKind::Repository { .. } => return None,
        })
    }

    /// Asks with everything that would be sent, like the button in the Run tab and in Monitor.
    fn approve_button(&self, row: Row, job: JobId, cx: &App) -> Stateful<Div> {
        let ws = row.0.workspace.clone();
        self.button("approve", row, "check", "Approve…", ButtonVariant::Secondary, cx).on_click(move |_, _, cx| crate::schedule_service::approve(ws.clone(), job.clone(), cx))
    }

    pub(super) fn render_item(&self, project: &ProjectInbox, item: &PendingItem, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let row = (project, item);
        let review = review_of(&item.kind).map(|place| {
            let event = ApprovalsEvent { project: ProjectRef::of(&project.workspace), place };
            self.button("review", row, "external-link", "Review", ButtonVariant::Secondary, cx).on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone())))
        });
        let forget = item.can_be_dismissed().then(|| {
            let (shown, ws) = (item.clone(), project.workspace.clone());
            let label = if matches!(&item.kind, PendingKind::UnansweredQuestion { question: Some(question), .. } if question.allowed) { "Take back" } else { "Dismiss" };
            self.button("dismiss", row, "close", label, ButtonVariant::Ghost, cx).on_click(cx.listener(move |this, _, _, cx| {
                let shown = shown.clone();
                this.decide(ws.clone(), move |ws| dismiss(ws, &shown).map(|()| None), cx);
            }))
        });
        let revoke = item.allowed.is_some().then(|| {
            let (shown, ws) = (item.clone(), project.workspace.clone());
            self.button("revoke", row, "close", "Revoke", ButtonVariant::Secondary, cx).on_click(cx.listener(move |this, _, _, cx| {
                let shown = shown.clone();
                this.decide(ws.clone(), move |ws| revoke_let_through(ws, &shown).map(Some), cx);
            }))
        });
        let action = self.render_action(row, cx);
        // Never cut: a yes to half a host name is a yes to nobody knows what.
        let title = h_flex()
            .flex_wrap()
            .gap_x(space::MD)
            .items_baseline()
            .child(div().max_w_full().font_weight(FontWeight::SEMIBOLD).child(item.what.clone()))
            .child(div().max_w_full().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(item.place.clone()));
        let line = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_x(space::LG)
            .gap_y(space::SM)
            .items_center()
            .child(v_flex().flex_1().min_w(px(TEXT_MIN_W)).gap(space::XXS).child(title).child(div().text_size(px(text_size::caption())).text_color(tk.text_secondary).child(item.why.clone())))
            .children(when(item).map(|when| div().flex_none().text_size(px(text_size::micro())).text_color(tk.text_tertiary).child(when)))
            .child(h_flex().flex_none().gap(space::SM).children(forget).children(review).children(action).children(revoke));
        let opened = match &item.kind {
            PendingKind::Captures(waiting) if self.opened.as_ref().is_some_and(|(key, open)| (key, open) == (&project.key, waiting)) => Some(self.render_captures(row, waiting, cx).into_any_element()),
            PendingKind::Hook(hook) => self.shown_hook(&project.key, hook, cx).map(IntoElement::into_any_element),
            PendingKind::UnansweredQuestion { id, question: Some(question), .. } if self.shows_question(&project.key, *id) => Some(self.render_question(row, question, cx).into_any_element()),
            _ => None,
        };
        v_flex().flex_none().gap(space::MD).py(space::MD).border_t_1().border_color(tk.divider).child(line).children(opened)
    }
}

#[cfg(test)]
mod tests {
    use super::{button_id, review_of, when};
    use crate::approvals_view::ReviewPlace;
    use crate::workbench::SettingsPart;
    use req_core::project_ref::ProjectKey;
    use std::path::Path;
    use req_core::approvals_inbox::{PendingItem, PendingKind};

    fn item(id: u64, times: u32) -> PendingItem {
        let kind = PendingKind::BlockedHost { id, collection: None, request: None, allow: None };
        PendingItem { kind, what: "a".into(), place: "b".into(), why: "c".into(), at_ms: Some(req_core::app_paths::now_ms()), times, allowed: None }
    }

    #[test]
    fn rows_that_look_alike_have_their_own_buttons() {
        let shop = ProjectKey::of_dir(Path::new("C:/work/shop"));
        assert_ne!(button_id("allow", &shop, &item(1, 1)), button_id("allow", &shop, &item(2, 1)));
        assert_ne!(button_id("allow", &shop, &item(1, 1)), button_id("dismiss", &shop, &item(1, 1)));
    }

    #[test]
    fn rows_of_two_projects_have_their_own_buttons() {
        let [shop, billing] = ["C:/work/shop", "C:/work/billing"].map(|dir| ProjectKey::of_dir(Path::new(dir)));
        let row = item(1, 1);
        assert_ne!(button_id("allow", &shop, &row), button_id("allow", &billing, &row));
        assert_eq!(button_id("allow", &shop, &row), button_id("allow", &ProjectKey::of_dir(Path::new("c:/WORK/shop/")), &row));
    }

    #[test]
    fn review_leads_to_the_part_of_the_settings_that_decides() {
        let part = |kind: PendingKind| match review_of(&kind) {
            Some(ReviewPlace::CollectionSettings(collection, part)) => Some((collection, part)),
            _ => None,
        };
        let shop = || Some("shop".to_string());
        assert_eq!(part(PendingKind::BlockedHost { id: 1, collection: shop(), request: None, allow: None }), Some(("shop".into(), SettingsPart::Access)));
        assert_eq!(part(PendingKind::Repository { path: "C:/work".into(), collection: shop() }), Some(("shop".into(), SettingsPart::General)));
    }

    #[test]
    fn a_row_says_how_often_it_happened() {
        assert_eq!(when(&item(1, 1)).as_deref(), Some("just now"));
        assert_eq!(when(&item(1, 3)).as_deref(), Some("3 times, last just now"));
        assert_eq!(when(&PendingItem { at_ms: None, ..item(1, 1) }), None);
    }
}
