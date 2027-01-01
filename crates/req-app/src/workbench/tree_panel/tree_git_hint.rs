//! The quiet row under the tree that says why there are no git marks; a click opens the settings with
//! the "Trust this repository" switch, the "x" puts it away for this repository.

use super::super::settings_part::SettingsPart;
use super::{TreeEvent, TreePanel};
use crate::design_tokens::{ROW_H, icon, space, text_size, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, button_icon, ui_icon_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::git_hint_dismissal::GitHintDismissal;
use req_core::git_repository_trust::RepositoryAccess;
use req_core::workspace_store::TreeNode;

/// `None` when there is nothing to explain.
fn why_no_marks(access: &RepositoryAccess) -> Option<String> {
    match access {
        RepositoryAccess::NotNeeded | RepositoryAccess::Trusted { problem: None, .. } => None,
        RepositoryAccess::Untrusted { repository } => Some(format!("Git marks are off: this folder belongs to a repository at {}. Trust it in settings.", repository.display())),
        RepositoryAccess::Trusted { repository, problem: Some(problem) } => Some(format!("Git marks are off for the repository at {}. {problem}", repository.display())),
        RepositoryAccess::Refused { repository, reason } => Some(format!("Git marks are off: this folder belongs to a repository at {repository}, but {reason}")),
    }
}

impl TreePanel {
    pub(super) fn render_git_hint(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.git_hint.hides(&self.repository) {
            return None;
        }
        let text = SharedString::from(why_no_marks(&self.repository)?);
        // The switch is in the settings of every collection.
        let collection = self.tree.iter().find_map(|node| match node {
            TreeNode::Folder { path, .. } => Some(path.clone()),
            TreeNode::Request { .. } => None,
        })?;
        let tk = tokens(cx);
        let hint = h_flex()
            .id("tree-git-hint")
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(space::SM)
            .px(space::LG)
            .text_size(px(text_size::caption()))
            .text_color(tk.text_secondary)
            .cursor_pointer()
            .hover(|s| s.bg(tk.hover).text_color(tk.text))
            .child(button_icon("info", icon::SM))
            .child(div().min_w_0().truncate().child("Git marks are off"))
            .when(self.menu.is_none(), |d| d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(TreeEvent::Settings(collection.clone(), Some(SettingsPart::General)))));
        let dismiss = GitHintDismissal::can_dismiss(&self.repository).then(|| {
            ui_icon_button("tree-git-hint-dismiss", "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx)
                .tooltip(|window, cx| Tooltip::new("Don't show this again for this repository").build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_git_hint(cx)))
        });
        // Side by side, so a click on the "x" is not one on the hint.
        Some(h_flex().flex_none().h(px(ROW_H)).items_center().border_t_1().border_color(tk.border).child(hint).children(dismiss.map(|button| div().flex_none().px(space::XS).child(button))))
    }

    fn dismiss_git_hint(&mut self, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        if let Err(err) = self.git_hint.dismiss(ws, &self.repository) {
            ui_toast::show(Toast::error(format!("The hint will be back after a restart: {err:#}")), cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::why_no_marks;
    use req_core::git_repository_trust::RepositoryAccess;

    #[test]
    fn the_hint_names_the_repository_and_the_reason() {
        let repository = std::path::PathBuf::from("C:\\big\\.git");
        assert_eq!(why_no_marks(&RepositoryAccess::NotNeeded), None);
        assert_eq!(why_no_marks(&RepositoryAccess::Trusted { repository: repository.clone(), problem: None }), None);
        let untrusted = why_no_marks(&RepositoryAccess::Untrusted { repository: repository.clone() }).unwrap();
        assert_eq!(untrusted, "Git marks are off: this folder belongs to a repository at C:\\big\\.git. Trust it in settings.");
        assert!(why_no_marks(&RepositoryAccess::Trusted { repository, problem: Some("Why.") }).unwrap().ends_with("Why."));
        let refused = why_no_marks(&RepositoryAccess::Refused { repository: "//host/x".into(), reason: "no." }).unwrap();
        assert!(refused.contains("//host/x") && !refused.contains("Trust it"));
    }
}
