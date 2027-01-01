//! "General": what the request log keeps, git marks for a workspace inside a larger repository, and the folder with the
//! requests.

use super::super::settings_page::{ROWS_PAGE_W, caption, page};
use super::CollectionSettingsView;
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_button::{ButtonSize, ButtonVariant, button_icon, ui_button};
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use crate::ui::ui_toolbar::{segment, segments};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use req_core::git_repository_trust::{RepositoryAccess, distrust_repository, repository_access, trust_repository};
use req_core::trusted_collection_store::CaptureMode;
use std::path::PathBuf;

const MODES: [(CaptureMode, &str); 3] = [(CaptureMode::Off, "Off"), (CaptureMode::Errors, "Errors only"), (CaptureMode::All, "Everything")];
const TRUST_NOTE: &str = "Marks new and changed items in the tree. Trust only a repository you know: git reads its files. Counts for the whole workspace folder; if the path changes, you are asked again.";

impl CollectionSettingsView {
    /// Reads files of the repository, so off the UI thread.
    pub(super) fn reload_repository(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.clone();
        let task = cx.background_spawn(async move { repository_access(&ws) });
        cx.spawn(async move |this, cx| {
            let access = task.await;
            this.update(cx, |this, cx| {
                if this.repository != access {
                    this.repository = access;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// `shown`: the path beside the switch, so the yes is about exactly that.
    fn set_repository_trust(&mut self, shown: PathBuf, on: bool, cx: &mut Context<Self>) {
        let saved = if on { trust_repository(&self.workspace, &shown) } else { distrust_repository(&self.workspace) };
        if self.kept(saved, cx).is_some() {
            self.repository = if on { RepositoryAccess::Trusted { repository: shown, problem: None } } else { RepositoryAccess::Untrusted { repository: shown } };
        }
        // Also after an error: the repository is another one now.
        self.reload_repository(cx);
        cx.notify();
    }

    fn render_capture(&self, cx: &mut Context<Self>) -> Div {
        let options = MODES.map(|(mode, label)| {
            segment(SharedString::from(format!("capture-{label}")), label, self.capture == mode, cx).on_click(cx.listener(move |this, _, _, cx| {
                let saved = this.trusted().and_then(|mut trusted| trusted.set_capture_mode(mode));
                if this.kept(saved, cx).is_some() {
                    this.capture = mode;
                }
            }))
        });
        ui_setting_row("Request log", Some("Bodies the log keeps. Secrets are masked.".into()), segments(cx).children(options), cx)
    }

    /// `None` when the workspace belongs to no other repository.
    fn render_repository(&self, cx: &mut Context<Self>) -> Option<Div> {
        let tk = tokens(cx);
        let (path, trusted, warning) = match &self.repository {
            RepositoryAccess::NotNeeded => return None,
            RepositoryAccess::Untrusted { repository } => (repository.display().to_string(), Some((repository.clone(), false)), None),
            RepositoryAccess::Trusted { repository, problem } => (repository.display().to_string(), Some((repository.clone(), true)), problem.map(|problem| format!("No marks all the same. {problem}"))),
            RepositoryAccess::Refused { repository, reason } => (repository.clone(), None, Some(format!("Marks stay off: {reason}"))),
        };
        let note = trusted.as_ref().map(|_| TRUST_NOTE.into());
        let switch = trusted.map(|(shown, on)| Switch::new("repository-trust").label("Trust this repository").checked(on).on_click(cx.listener(move |this, on: &bool, _, cx| this.set_repository_trust(shown.clone(), *on, cx))));
        let below = v_flex().w_full().gap(space::XXS).child(caption(format!("This workspace belongs to a git repository outside its folder: {path}"), tk.text_secondary)).children(warning.map(|text| caption(text, tk.warning)));
        Some(ui_setting_row("Git marks", note, div().children(switch), cx).child(below))
    }

    pub(super) fn render_general(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let folder = self.workspace.root().join(&self.collection);
        let open = ui_button("collection-folder", ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child(button_icon("folder", icon::MD)).child("Open folder").on_click(move |_, _, cx| cx.open_with_system(&folder));
        let rows = [Some(self.render_capture(cx)), self.render_repository(cx), Some(ui_setting_row("Folder", Some("Requests are plain files here.".into()), open, cx))];
        let rows = rows.into_iter().flatten().map(IntoElement::into_any_element).collect();
        page("collection-general", ROWS_PAGE_W, vec![ui_setting_group(None, rows, cx).into_any_element()])
    }
}
