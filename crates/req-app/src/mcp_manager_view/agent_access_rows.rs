//! Top of Settings > MCP server: what agents may do right now beyond or below the permissions, with the button that ends it: groups
//! allowed for this session, and projects whose agent tools are locked.

use super::McpManagerView;
use super::manager_widgets::group_title;
use crate::app_root_agent_alerts::unlock_tools;
use crate::mcp_runtime::McpRuntime;
use crate::open_projects::label_if_several;
use crate::send_question_rows::caller_label;
use crate::ui::ui_button::{ButtonSize, ButtonVariant, ui_button};
use crate::ui::ui_setting_row::{ui_setting_group, ui_setting_row};
use gpui_kit::*;
use req_core::caller_policy::Caller;
use req_core::project_ref::ProjectKey;
use req_core::secret_guess_guard::locked_agents;
use std::path::PathBuf;

/// One row per project, whoever is locked in it: one press unlocks them all.
fn by_project(locked: Vec<(PathBuf, Caller)>) -> Vec<(PathBuf, Vec<Caller>)> {
    let mut rows: Vec<(PathBuf, Vec<Caller>)> = Vec::new();
    for (root, caller) in locked {
        match rows.iter_mut().find(|(of, _)| *of == root) {
            Some((_, callers)) => callers.push(caller),
            None => rows.push((root, vec![caller])),
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}


impl McpManagerView {
    pub(super) fn session_rows(&self, cx: &mut Context<Self>) -> Option<Div> {
        let allows = cx.global::<McpRuntime>().session_allows.clone();
        let rows: Vec<AnyElement> = allows.all().into_iter().enumerate().map(|(index, (project, group))| {
            let place = label_if_several(&project, cx).map(|label| format!("In project {label}. "));
            let note = format!("{}Not asked again until you revoke it or close the app.", place.unwrap_or_default());
            let button = ui_button(("mcp-session-revoke", index), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Revoke").on_click(cx.listener(move |_, _, _, cx| {
                cx.global::<McpRuntime>().session_allows.revoke(&project, group);
                cx.notify();
            }));
            ui_setting_row(group_title(group), Some(note.into()), button, cx).into_any_element()
        }).collect();
        (!rows.is_empty()).then(|| ui_setting_group(Some("Allowed for this session"), rows, cx))
    }

    pub(super) fn locked_rows(&self, cx: &mut Context<Self>) -> Option<Div> {
        let locked = by_project(locked_agents());
        let rows: Vec<AnyElement> = locked
            .into_iter()
            .enumerate()
            .map(|(index, (root, callers))| {
                let place = label_if_several(&ProjectKey::of_dir(&root), cx).map(|label| format!(" of project {label}")).unwrap_or_default();
                let who = callers.iter().map(|caller| caller_label(*caller)).collect::<Vec<_>>().join(" and ");
                let note = "Several calls held the value of a secret. Reading still works, unless one of the reading calls held one too. One call is forgiven every 10 minutes, but none with a value under 8 characters.".to_string();
                let caller = callers[0];
                let button = ui_button(("mcp-unlock", index), ButtonVariant::Secondary, ButtonSize::Md, false, false, cx).child("Unlock agent tools").on_click(cx.listener({
                    let place = place.clone();
                    move |_, _, _, cx| {
                        unlock_tools(&root, caller, &place, cx);
                        cx.notify();
                    }
                }));
                ui_setting_row(format!("{who}{place}"), Some(note.into()), button, cx).into_any_element()
            })
            .collect();
        (!rows.is_empty()).then(|| ui_setting_group(Some("Locked tools"), rows, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::by_project;
    use req_core::caller_policy::Caller;

    #[test]
    fn a_project_has_one_row_whoever_is_locked() {
        let rows = by_project(vec![("b".into(), Caller::Mcp), ("a".into(), Caller::Chat), ("b".into(), Caller::Chat)]);
        assert_eq!(rows, [("a".into(), vec![Caller::Chat]), ("b".into(), vec![Caller::Mcp, Caller::Chat])]);
    }
}
