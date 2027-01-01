//! One open tab that is not a request: settings of a collection or folder, a run, or a WebSocket,
//! behind the same few calls.

use super::collection_settings_tab::CollectionSettingsView;
use super::folder_settings_tab::FolderSettingsView;
use super::run_tab::RunView;
use super::websocket_tab::WebSocketView;
use crate::design_tokens::EDITOR_PANEL_NARROW_W;
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;

pub(crate) struct SettingsTab {
    pub id: u64,
    pub collection: String,
    pub view: SettingsView,
    pub _sub: Subscription,
}

#[derive(Clone)]
pub(crate) enum SettingsView {
    Collection(Entity<CollectionSettingsView>),
    Folder(ItemPath, Entity<FolderSettingsView>),
    Run(ItemPath, Entity<RunView>),
    WebSocket(ItemPath, Entity<WebSocketView>),
}

impl SettingsTab {
    pub fn title(&self) -> String {
        match &self.view {
            SettingsView::Collection(_) => self.collection.clone(),
            SettingsView::Folder(path, _) | SettingsView::WebSocket(path, _) => path.name().to_string(),
            SettingsView::Run(path, _) => format!("Run {}", path.name()),
        }
    }

    /// What kind of tab this is, after its place in the breadcrumb.
    pub fn kind_name(&self) -> String {
        match &self.view {
            SettingsView::Collection(_) | SettingsView::Folder(..) => "Settings".to_string(),
            SettingsView::Run(..) => "Run".to_string(),
            SettingsView::WebSocket(path, _) => path.name().to_string(),
        }
    }

    pub fn icon(&self) -> &'static str {
        match &self.view {
            SettingsView::Collection(_) => "settings",
            SettingsView::Folder(..) => "folder",
            SettingsView::Run(..) => "play",
            SettingsView::WebSocket(..) => "activity",
        }
    }

    /// For the title of the window.
    pub fn window_name(&self) -> String {
        match &self.view {
            SettingsView::Run(..) | SettingsView::WebSocket(..) => self.title(),
            _ => format!("{} settings", self.title()),
        }
    }

    /// Columns that do not fit beside each other into a panel `width` wide go below each other.
    pub fn fit(&self, width: f32, cx: &mut App) {
        match &self.view {
            SettingsView::Collection(view) => view.update(cx, |view, cx| view.fit(width, cx)),
            SettingsView::Run(_, view) => view.update(cx, |view, _| view.stacked = width < EDITOR_PANEL_NARROW_W),
            SettingsView::WebSocket(_, view) => view.update(cx, |view, _| view.stacked = width < EDITOR_PANEL_NARROW_W),
            SettingsView::Folder(_, view) => view.update(cx, |view, cx| view.fit(width, cx)),
        }
    }

    /// Hooks that were typed here, or a variable that cannot be saved as it is: everything else in these tabs saves itself.
    pub fn has_unsaved(&self, cx: &App) -> bool {
        match &self.view {
            SettingsView::Collection(view) => view.read(cx).hooks.read(cx).is_unsaved(cx) || view.read(cx).has_unsaved_rows(cx),
            SettingsView::Folder(_, view) => view.read(cx).hooks.read(cx).is_unsaved(cx),
            SettingsView::Run(..) | SettingsView::WebSocket(..) => false,
        }
    }

    pub fn element(&self) -> AnyElement {
        match &self.view {
            SettingsView::Collection(view) => view.clone().into_any_element(),
            SettingsView::Folder(_, view) => view.clone().into_any_element(),
            SettingsView::Run(_, view) => view.clone().into_any_element(),
            SettingsView::WebSocket(_, view) => view.clone().into_any_element(),
        }
    }

    pub fn is_running(&self, cx: &App) -> bool {
        matches!(&self.view, SettingsView::Run(_, view) if view.read(cx).is_running())
    }

    /// What the tab shows is still on disk.
    pub fn exists(&self, ws: &Workspace) -> bool {
        match &self.view {
            SettingsView::Collection(_) => ws.root().join(&self.collection).is_dir(),
            SettingsView::Folder(path, _) | SettingsView::Run(path, _) => ws.root().join(path.as_str()).is_dir(),
            SettingsView::WebSocket(path, _) => ws.is_websocket(path),
        }
    }

    /// The folder the tab is about: its own, or the one its WebSocket is in.
    pub fn folder(&self) -> Option<ItemPath> {
        match &self.view {
            SettingsView::Collection(_) => ItemPath::parse(&self.collection).ok(),
            SettingsView::Folder(path, _) | SettingsView::Run(path, _) => Some(path.clone()),
            SettingsView::WebSocket(path, _) => path.parent(),
        }
    }

    pub fn save_now(&self, cx: &mut App) {
        match &self.view {
            SettingsView::Collection(view) => {
                view.update(cx, |view, cx| view.save_all(cx));
            }
            SettingsView::Folder(_, view) => view.update(cx, |view, cx| view.save_now(cx)),
            SettingsView::Run(..) => {}
            SettingsView::WebSocket(_, view) => view.update(cx, |view, cx| view.save_now(cx)),
        }
    }
}
