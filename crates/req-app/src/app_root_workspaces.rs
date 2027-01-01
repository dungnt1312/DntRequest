//! The recent projects. Switching a panel puts a new `Workbench` in place of the old one, so nothing of the old
//! folder (tabs, undo, connections) can act on the new one; which tabs were open is remembered per folder.

use crate::saved_editor_panels::{SavedEditorPanel, mirror_focused, saved_panels_of};
use crate::ui_prefs::{RecentWorkspace, UiPrefs};
use req_core::editor_panel_id::EditorPanelId;
use req_core::project_ref::ProjectKey;
use std::path::Path;

const RECENT_WORKSPACES: usize = 8;

fn key(project: &RecentWorkspace) -> ProjectKey {
    ProjectKey::of_dir(Path::new(&project.dir))
}

/// To the top of the list, once.
pub(crate) fn remember_project(recent: &mut Vec<RecentWorkspace>, left: RecentWorkspace) {
    recent.retain(|w| key(w) != key(&left));
    recent.insert(0, left);
    recent.truncate(RECENT_WORKSPACES);
}

/// The project that panel `id` leaves goes to the top of the recent list with what was open in it, and the one in
/// `dir` comes out of the list as it was the last time; when it is not there but in another panel, it starts with the
/// environments chosen there. Returns the panel as it is now.
pub(crate) fn move_panel_to(prefs: &mut UiPrefs, id: EditorPanelId, dir: &Path) -> Option<SavedEditorPanel> {
    let mut saved = saved_panels_of(prefs);
    let elsewhere = saved.panels.iter().find(|panel| panel.id != id && panel.key() == ProjectKey::of_dir(dir));
    let as_there = elsewhere.map(|panel| RecentWorkspace { environments: panel.project.environments.clone(), ..Default::default() }).unwrap_or_default();
    let panel = saved.get_mut(id)?;
    let recent = &mut prefs.recent_workspaces;
    let at = recent.iter().position(|w| key(w) == ProjectKey::of_dir(dir));
    let next = at.map_or(as_there, |at| recent.remove(at));
    let left = std::mem::replace(&mut panel.project, RecentWorkspace { dir: dir.display().to_string(), ..next });
    remember_project(recent, left);
    let panel = panel.clone();
    mirror_focused(prefs, saved);
    Some(panel)
}

#[cfg(test)]
mod tests {
    use super::{RECENT_WORKSPACES, move_panel_to};
    use crate::ui_prefs::UiPrefs;
    use req_core::editor_panel_id::EditorPanelId;
    use std::path::Path;

    const PANEL: EditorPanelId = EditorPanelId(1);

    #[test]
    fn each_folder_gets_its_own_tabs_back() {
        let mut prefs = UiPrefs { workspace_dir: Some("C:\\work\\one".into()), open_tabs: vec!["shop/a".into()], active_tab: Some("shop/a".into()), ..Default::default() };
        prefs.environments.insert("shop".into(), "dev".into());
        move_panel_to(&mut prefs, PANEL, Path::new("C:\\work\\two")).unwrap();
        assert!(prefs.open_tabs.is_empty() && prefs.active_tab.is_none() && prefs.environments.is_empty());
        assert_eq!((prefs.workspace_dir.as_deref(), prefs.recent_workspaces.len()), (Some("C:\\work\\two"), 1));
        prefs.panels.as_mut().unwrap().panels[0].project.open_tabs = vec!["b".into()];
        // Another spelling of the first folder.
        move_panel_to(&mut prefs, PANEL, Path::new("c:\\WORK\\one\\")).unwrap();
        assert_eq!((prefs.open_tabs.as_slice(), prefs.environments["shop"].as_str()), (["shop/a".to_string()].as_slice(), "dev"));
        assert_eq!(prefs.recent_workspaces.iter().map(|w| (w.dir.as_str(), w.open_tabs.len())).collect::<Vec<_>>(), [("C:\\work\\two", 1)]);
    }

    #[test]
    fn a_project_of_another_panel_starts_with_its_environments() {
        let read = |project: serde_json::Value| serde_json::from_value::<UiPrefs>(serde_json::json!({"panels": {"focused": 1, "panels": [
            {"id": 1, "project": {"dir": "C:\\w\\one"}}, {"id": 2, "project": project}]}})).unwrap();
        let mut prefs = read(serde_json::json!({"dir": "C:\\w\\two", "environments": {"bank": "staging"}, "open_tabs": ["bank/a"], "active_tab": "bank/a"}));
        let panel = move_panel_to(&mut prefs, PANEL, Path::new("c:\\w\\TWO")).unwrap();
        assert_eq!((panel.project.environments["bank"].as_str(), panel.project.open_tabs.len()), ("staging", 0));
    }

    #[test]
    fn the_list_stays_short() {
        let mut prefs = UiPrefs { workspace_dir: Some("C:\\w\\first".into()), ..Default::default() };
        for n in 0..20 {
            move_panel_to(&mut prefs, PANEL, Path::new(&format!("C:\\w\\{n}"))).unwrap();
        }
        assert_eq!((prefs.recent_workspaces.len(), prefs.recent_workspaces[0].dir.as_str()), (RECENT_WORKSPACES, "C:\\w\\18"));
    }
}
