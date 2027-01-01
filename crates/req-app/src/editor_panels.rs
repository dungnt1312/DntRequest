//! The panels (editor groups) of the window. A panel is one `Workbench`, which owns project, tabs, environments
//! and split; choosing another project puts a new `Workbench` in its place. There is always at least one, and one of
//! them has the focus: the sidebar, the header and the shortcuts are about it.

use crate::workbench::Workbench;
use gpui_kit::{Entity, Subscription};
use req_core::editor_panel_id::EditorPanelId;
use req_core::editor_panel_layout::EditorPanelLayout;

pub(crate) struct EditorPanel {
    pub id: EditorPanelId,
    pub workbench: Entity<Workbench>,
    /// Active tab and opened requests last seen, to notice that another request was opened.
    pub seen_active_tab: Option<u64>,
    pub seen_opens: u64,
    /// Dropped with the panel: no late event of a replaced workbench reaches the root.
    pub _subs: [Subscription; 3],
}

pub(crate) struct EditorPanels {
    list: Vec<EditorPanel>,
    focused: EditorPanelId,
    /// Holds exactly the panels of `list`.
    pub layout: EditorPanelLayout,
    /// (width, height) of the room for all of them when they were drawn last.
    pub area: (f32, f32),
    /// Where a dragged tab would go now.
    pub drop: Option<crate::panel_drop_areas::DropHover>,
}

impl EditorPanels {
    /// `list` is not empty; `focused` and the panels of `layout` are in it (`saved_panels_of`).
    pub fn new(list: Vec<EditorPanel>, focused: EditorPanelId, layout: EditorPanelLayout) -> Self {
        Self { list, focused, layout, area: (0., 0.), drop: None }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// False when there is no such panel.
    pub fn focus(&mut self, id: EditorPanelId) -> bool {
        let known = self.get(id).is_some();
        if known {
            self.focused = id;
        }
        known
    }

    pub fn add(&mut self, panel: EditorPanel, layout: EditorPanelLayout) {
        self.list.push(panel);
        self.layout = layout;
    }

    /// `heir` gets the focus if the panel had it.
    pub fn remove(&mut self, id: EditorPanelId, heir: EditorPanelId, layout: EditorPanelLayout) {
        self.list.retain(|panel| panel.id != id);
        self.layout = layout;
        if self.focused == id {
            self.focused = heir;
        }
    }

    pub fn focused_id(&self) -> EditorPanelId {
        self.focused
    }

    pub fn focused(&self) -> &EditorPanel {
        self.get(self.focused).expect("the focused panel is in the list")
    }

    pub fn focused_mut(&mut self) -> &mut EditorPanel {
        let id = self.focused;
        self.list.iter_mut().find(|panel| panel.id == id).expect("the focused panel is in the list")
    }

    pub fn get(&self, id: EditorPanelId) -> Option<&EditorPanel> {
        self.list.iter().find(|panel| panel.id == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &EditorPanel> {
        self.list.iter()
    }

    pub fn get_mut(&mut self, id: EditorPanelId) -> Option<&mut EditorPanel> {
        self.list.iter_mut().find(|panel| panel.id == id)
    }

    /// The panel shows another project from now on.
    pub fn replace(&mut self, panel: EditorPanel) {
        if let Some(place) = self.get_mut(panel.id) {
            *place = panel;
        }
    }
}