//! The panels (editor groups) as `ui-prefs.json` remembers them: each with its project, tabs, environments and
//! layout. The flat fields of older versions stay and repeat the focused panel, since the command line and an
//! older version of the app read them.

use crate::ui_prefs::{RecentWorkspace, UiPrefs};
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::EditorPanelLayout;
use req_core::project_ref::ProjectKey;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedEditorPanels {
    pub panels: Vec<SavedEditorPanel>,
    /// How they share the window; `None` = not known: side by side.
    #[serde(deserialize_with = "layout_or_none")]
    pub layout: Option<EditorPanelLayout>,
    pub focused: EditorPanelId,
    /// Ids are not used again: drafts name the panel they belong to.
    pub next_id: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedEditorPanel {
    pub id: EditorPanelId,
    pub project: RecentWorkspace,
    /// Share of the split taken by the request (`None` = default).
    pub request_share: Option<f32>,
    pub side_by_side: bool,
}

/// An unreadable layout must not take the rest of the prefs with it.
fn layout_or_none<'de, D: Deserializer<'de>>(from: D) -> Result<Option<EditorPanelLayout>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).ok())
}

impl SavedEditorPanels {
    /// Of panels that `saved_panels_of` read.
    pub fn layout(&self) -> EditorPanelLayout {
        self.layout.clone().unwrap_or(EditorPanelLayout::Panel(self.focused))
    }

    /// The other panels with the project of panel `id`.
    pub fn same_project(&self, id: EditorPanelId) -> Vec<EditorPanelId> {
        let project = self.panels.iter().find(|panel| panel.id == id).map(SavedEditorPanel::key);
        self.panels.iter().filter(|panel| panel.id != id && Some(panel.key()) == project).map(|panel| panel.id).collect()
    }

    pub fn get_mut(&mut self, id: EditorPanelId) -> Option<&mut SavedEditorPanel> {
        self.panels.iter_mut().find(|panel| panel.id == id)
    }

    pub fn focused(&self) -> Option<&SavedEditorPanel> {
        self.panels.iter().find(|panel| panel.id == self.focused)
    }
}

impl SavedEditorPanel {
    pub fn key(&self) -> ProjectKey {
        ProjectKey::of_dir(self.project.dir.as_ref())
    }
}

/// The project a command line without `--workspace` is about; `None` when the panels show different ones.
pub fn only_project(prefs: &UiPrefs) -> Option<PathBuf> {
    let saved = saved_panels_of(prefs);
    let first = saved.panels.first()?;
    saved.panels.iter().all(|panel| panel.key() == first.key()).then(|| PathBuf::from(&first.project.dir))
}

/// The saved panels, at least one of them, one focused, and each once in the layout. Without any, the flat fields
/// become the first one.
pub fn saved_panels_of(prefs: &UiPrefs) -> SavedEditorPanels {
    let mut saved = prefs.panels.clone().unwrap_or_default();
    if saved.panels.is_empty() {
        let project = RecentWorkspace {
            dir: prefs.workspace_dir().display().to_string(),
            environments: prefs.environments.clone(),
            open_tabs: prefs.open_tabs.clone(),
            active_tab: prefs.active_tab.clone(),
            collapsed_folders: prefs.collapsed_folders.clone(),
            recent_requests: prefs.recent_requests.clone(),
            last_save_folder: prefs.last_save_folder.clone(),
        };
        saved.panels.push(SavedEditorPanel { id: EditorPanelId(1), project, request_share: prefs.request_share, side_by_side: prefs.side_by_side });
    }
    if saved.focused().is_none() {
        saved.focused = saved.panels[0].id;
    }
    let used = saved.panels.iter().map(|panel| panel.id.0).max().unwrap_or(0);
    saved.next_id = saved.next_id.max(used.saturating_add(1));
    // Two panels with one id cannot be told apart: the second one becomes a new one, with its tabs.
    let mut seen = BTreeSet::new();
    for panel in &mut saved.panels {
        if !seen.insert(panel.id) {
            panel.id = EditorPanelId(saved.next_id);
            saved.next_id += 1;
            seen.insert(panel.id);
        }
    }
    let ids: Vec<_> = saved.panels.iter().map(|panel| panel.id).collect();
    saved.layout = Some(saved.layout.take().unwrap_or(EditorPanelLayout::Panel(ids[0])).repaired(&ids));
    saved
}

/// Stores the panels, and the focused one in the flat fields as well.
pub fn mirror_focused(prefs: &mut UiPrefs, saved: SavedEditorPanels) {
    if let Some(panel) = saved.focused() {
        let project = panel.project.clone();
        prefs.workspace_dir = Some(project.dir);
        prefs.environments = project.environments;
        prefs.open_tabs = project.open_tabs;
        prefs.active_tab = project.active_tab;
        prefs.collapsed_folders = project.collapsed_folders;
        prefs.recent_requests = project.recent_requests;
        prefs.last_save_folder = project.last_save_folder;
        prefs.request_share = panel.request_share;
        prefs.side_by_side = panel.side_by_side;
    }
    prefs.panels = Some(saved);
}

#[cfg(test)]
mod tests {
    use super::{SavedEditorPanel, mirror_focused, only_project, saved_panels_of};
    use crate::ui_prefs::{RecentWorkspace, UiPrefs};
    use req_core::editor_panel_id::EditorPanelId;
    use req_core::editor_panel_layout::SplitAxis;
    use serde_json::json;
    use std::path::PathBuf;

    fn read(json: serde_json::Value) -> UiPrefs {
        serde_json::from_value(json).unwrap()
    }

    /// What `scripts/e2e/make_profile.py` writes, with the rest of a used v0.2 profile.
    fn old() -> UiPrefs {
        read(json!({
            "dark": true, "workspace_dir": "C:\\p\\ws", "mcp_server_enabled": true, "mcp_server_port": 47964, "mcp_server_token": "t",
            "environments": {"shop": "dev", "bank": ""}, "open_tabs": ["shop/orders", "shop/metrics"], "active_tab": "shop/orders",
            "recent_requests": ["shop/orders"], "collapsed_folders": ["shop/odd"], "last_save_folder": "shop/auth",
            "request_share": 0.3, "side_by_side": true, "recent_workspaces": [{"dir": "C:\\p\\other", "open_tabs": ["a"]}],
        }))
    }

    #[test]
    fn old_prefs_become_one_panel() {
        let saved = saved_panels_of(&old());
        assert_eq!((saved.panels.len(), saved.focused, saved.next_id), (1, EditorPanelId(1), 2));
        let panel = &saved.panels[0];
        assert_eq!((panel.id, panel.request_share, panel.side_by_side), (EditorPanelId(1), Some(0.3), true));
        let project = &panel.project;
        assert_eq!((project.dir.as_str(), project.open_tabs.len(), project.active_tab.as_deref()), ("C:\\p\\ws", 2, Some("shop/orders")));
        assert_eq!((project.environments["shop"].as_str(), project.environments["bank"].as_str()), ("dev", ""));
        assert_eq!((project.recent_requests.len(), project.collapsed_folders.len(), project.last_save_folder.as_deref()), (1, 1, Some("shop/auth")));
    }

    #[test]
    fn v0_1_prefs_still_load() {
        let prefs = read(json!({"dark": true, "workspace_dir": "C:\\p\\ws", "environment": "old", "open_tabs": ["shop/login"], "active_tab": "shop/login", "monitor_range": "24h"}));
        assert_eq!(prefs.old_environment.as_deref(), Some("old"));
        let saved = saved_panels_of(&prefs);
        assert_eq!(saved.panels[0].project.open_tabs, ["shop/login"]);
        // An empty file is a first start: the default folder.
        let first = saved_panels_of(&read(json!({})));
        assert_eq!(first.panels[0].project.dir, UiPrefs::default().workspace_dir().display().to_string());
    }

    #[test]
    fn new_prefs_round_trip() {
        let mut prefs = old();
        let mut saved = saved_panels_of(&prefs);
        saved.panels.push(SavedEditorPanel { id: EditorPanelId(7), project: RecentWorkspace { dir: "C:\\p\\two".into(), ..Default::default() }, ..Default::default() });
        saved.focused = EditorPanelId(7);
        mirror_focused(&mut prefs, saved.clone());
        let again = saved_panels_of(&read(serde_json::to_value(&prefs).unwrap()));
        assert_eq!((again.panels, again.focused), (saved.panels, EditorPanelId(7)));
        assert_eq!(again.next_id, 8, "above every id in use");
        assert_eq!(prefs.recent_workspaces, old().recent_workspaces);
    }

    #[test]
    fn the_flat_fields_follow_the_focused_panel() {
        let mut prefs = old();
        let saved = saved_panels_of(&prefs);
        mirror_focused(&mut prefs, saved);
        // An older version finds everything where it was.
        let mut flat = serde_json::to_value(&prefs).unwrap();
        flat.as_object_mut().unwrap().remove("panels");
        let mut before = serde_json::to_value(old()).unwrap();
        before.as_object_mut().unwrap().remove("panels");
        assert_eq!(flat, before);

        let mut saved = saved_panels_of(&prefs);
        saved.get_mut(EditorPanelId(1)).unwrap().project.open_tabs = vec!["shop/new".into()];
        mirror_focused(&mut prefs, saved);
        assert_eq!(prefs.open_tabs, ["shop/new"]);
    }

    fn three() -> UiPrefs {
        let panel = |id: u32, dir: &str, tab: &str, environment: &str| {
            json!({"id": id, "project": {"dir": dir, "environments": {"shop": environment}, "open_tabs": [tab], "active_tab": tab}})
        };
        read(json!({"panels": {"panels": [panel(1, "C:\\p\\ws", "shop/a", "dev"), panel(2, "c:\\P\\ws\\", "shop/b", "staging"), panel(5, "C:\\p\\two", "bank/c", "")], "focused": 2, "next_id": 6}}))
    }

    #[test]
    fn three_panels_come_back_with_their_layout() {
        let mut prefs = three();
        let mut saved = saved_panels_of(&prefs);
        assert_eq!(saved.layout().order(), [1, 2, 5].map(EditorPanelId), "without a layout: side by side");
        let mut layout = saved.layout();
        layout.remove(EditorPanelId(5));
        layout.split(EditorPanelId(1), EditorPanelId(5), SplitAxis::Column, false);
        layout.move_divider(&[], 0, 700., 1500., (400., 260.));
        saved.layout = Some(layout.clone());
        mirror_focused(&mut prefs, saved.clone());
        let again = saved_panels_of(&read(serde_json::to_value(&prefs).unwrap()));
        assert_eq!((again.layout(), again.panels, again.focused, again.next_id), (layout, saved.panels, EditorPanelId(2), 6));
        assert_eq!((prefs.environments["shop"].as_str(), prefs.open_tabs.as_slice()), ("staging", ["shop/b".to_string()].as_slice()));
    }

    #[test]
    fn a_damaged_layout_loses_no_panel_and_no_other_setting() {
        for damaged in [json!({"split": {"axis": "row", "parts": [{"share": null, "node": {"panel": 1}}]}}), json!(5), json!({"panel": 77}), json!({"split": {"axis": "diagonal", "parts": []}})] {
            let mut file = serde_json::to_value(three()).unwrap();
            file["panels"]["layout"] = damaged;
            file["sidebar_width"] = json!(333.);
            let prefs = read(file);
            let saved = saved_panels_of(&prefs);
            assert_eq!((prefs.sidebar_width, saved.layout().order()), (Some(333.), [1, 2, 5].map(EditorPanelId).to_vec()));
        }
        // Two panels with one id: both stay.
        let mut file = serde_json::to_value(three()).unwrap();
        file["panels"]["panels"][1]["id"] = json!(1);
        let saved = saved_panels_of(&read(file));
        assert_eq!(saved.panels.iter().map(|panel| (panel.id.0, panel.project.open_tabs[0].as_str())).collect::<Vec<_>>(), [(1, "shop/a"), (6, "shop/b"), (5, "bank/c")]);
        assert_eq!((saved.layout().order().len(), saved.next_id), (3, 7));
    }

    #[test]
    fn the_command_line_takes_the_one_open_project() {
        assert_eq!(only_project(&old()), Some(PathBuf::from("C:\\p\\ws")));
        let mut prefs = three();
        assert_eq!(only_project(&prefs), None);
        // Two panels of one project, in another spelling.
        prefs.panels.as_mut().unwrap().panels.truncate(2);
        assert_eq!(only_project(&prefs), Some(PathBuf::from("C:\\p\\ws")));
        assert_eq!(saved_panels_of(&prefs).same_project(EditorPanelId(1)), [EditorPanelId(2)]);
        assert!(saved_panels_of(&three()).same_project(EditorPanelId(5)).is_empty());
    }

    #[test]
    fn a_focus_on_no_panel_falls_back_to_the_first() {
        let prefs = read(json!({"panels": {"panels": [{"id": 3, "project": {"dir": "C:\\p"}}], "focused": 9}}));
        let saved = saved_panels_of(&prefs);
        assert_eq!((saved.focused, saved.next_id), (EditorPanelId(3), 4));
    }
}