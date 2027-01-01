//! The settings of collections and folders, runs and WebSockets as tabs: they live next to the request tabs, share the id
//! space and the `active` id, and are never restored after a restart (revealed values must not outlive them). A
//! collection has one settings tab, whatever part of it somebody asks for.

use super::{ProjectItemChange, SingleTab, Workbench, WorkbenchEvent};
use super::workbench_lookups::new_tab_id;
use super::collection_settings_tab::{CollectionSettingsView, SettingsEvent};
use super::folder_settings_tab::{FolderSettingsChanged, FolderSettingsView};
use super::settings_part::SettingsPart;
use super::settings_tab_view::{SettingsTab, SettingsView};
use super::websocket_tab::WebSocketView;
use crate::design_tokens::{icon, space, tokens};
use crate::ui::ui_button::{ButtonSize, IconButtonVariant, button_icon, ui_icon_button};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::item_path::ItemPath;

impl Workbench {
    pub(crate) fn active_settings_tab(&self) -> Option<&SettingsTab> {
        self.settings_tabs.iter().find(|t| Some(t.id) == self.active)
    }

    /// The settings of `folder`, which may be a collection. `part`: what the caller means; `None` = as they were left.
    pub(crate) fn open_settings(&mut self, folder: &ItemPath, part: Option<SettingsPart>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = SingleTab::settings_of(folder);
        if self.has_single_tab(&tab) {
            self.show_settings(&tab, part, window, cx);
        } else {
            // It may be open in another panel.
            self.method_menu_open = false;
            self.env_menu_open = false;
            cx.notify();
            cx.emit(WorkbenchEvent::OpenSettings(folder.clone(), part));
        }
    }

    pub(crate) fn open_collection_settings(&mut self, collection: &str, part: Option<SettingsPart>, window: &mut Window, cx: &mut Context<Self>) {
        match ItemPath::parse(collection) {
            Ok(folder) => self.open_settings(&folder, part, window, cx),
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }

    /// Here, turned to `part`.
    pub(crate) fn show_settings(&mut self, tab: &SingleTab, part: Option<SettingsPart>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_single_tab(tab, window, cx);
        let Some((id, part)) = self.single_tab(tab).zip(part) else { return };
        match self.settings_tabs.iter().find(|tab| tab.id == id).map(|tab| &tab.view) {
            Some(SettingsView::Collection(view)) => view.update(cx, |view, cx| view.show(part, window, cx)),
            Some(SettingsView::Folder(_, view)) => view.update(cx, |view, cx| view.show(part, cx)),
            _ => {}
        }
    }

    pub(crate) fn open_websocket(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        self.open_single_tab(SingleTab::WebSocket(path.clone()), window, cx);
    }

    pub(super) fn open_single_tab(&mut self, tab: SingleTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_single_tab(&tab) {
            self.show_single_tab(&tab, window, cx);
        } else {
            // It may appear in another panel.
            self.method_menu_open = false;
            self.env_menu_open = false;
            cx.notify();
            cx.emit(WorkbenchEvent::OpenSingleTab(tab));
        }
    }

    pub(super) fn add_collection_settings(&mut self, collection: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ws), Ok(folder)) = (self.workspace.clone(), ItemPath::parse(collection)) else { return };
        let shared = cx.new(|cx| FolderSettingsView::new(ws, folder.clone(), window, cx));
        self.add_settings(folder, shared, window, cx);
    }

    pub(super) fn add_folder_settings(&mut self, folder: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let view = cx.new(|cx| FolderSettingsView::new(ws, folder.clone(), window, cx));
        self.add_settings(folder.clone(), view, window, cx);
    }

    fn add_settings(&mut self, folder: ItemPath, view: Entity<FolderSettingsView>, window: &mut Window, cx: &mut Context<Self>) {
        let id = new_tab_id();
        let Some(tab) = self.settings_tab(id, folder, view, window, cx) else { return };
        self.settings_tabs.push(tab);
        self.active = Some(id);
        self.state_changed(cx);
    }

    /// Around `view`, the settings of `folder` as such: inside those of a collection where the folder is one.
    pub(super) fn settings_tab(&mut self, id: u64, folder: ItemPath, view: Entity<FolderSettingsView>, window: &mut Window, cx: &mut Context<Self>) -> Option<SettingsTab> {
        let changed = cx.subscribe(&view, |this, _, _: &FolderSettingsChanged, cx| {
            this.refresh_environment(cx);
            cx.notify();
        });
        let hooks = Self::follow_hook_pane(&view.read(cx).hooks.clone(), None, window, cx);
        let sub = Subscription::join(changed, hooks);
        let collection = folder.collection().to_string();
        if folder.parent().is_some() {
            return Some(SettingsTab { id, collection, view: SettingsView::Folder(folder, view), _sub: sub });
        }
        let (ws, name, environment) = (self.workspace.clone()?, collection.clone(), self.selected_environment(&collection));
        let view = cx.new(|cx| CollectionSettingsView::new(ws, name, environment, view, window, cx));
        let events = cx.subscribe(&view, move |this, _, event: &SettingsEvent, cx| this.on_settings_event(id, event, cx));
        Some(SettingsTab { id, collection, view: SettingsView::Collection(view), _sub: Subscription::join(sub, events) })
    }

    pub(super) fn add_websocket(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let doc = match ws.read_websocket(path) {
            Ok(doc) => doc,
            Err(err) => return ui_toast::show(Toast::error(format!("{err:#}")), cx),
        };
        let workbench = cx.weak_entity();
        let view = cx.new(|cx| WebSocketView::new(workbench, ws, path.clone(), doc, window, cx));
        let id = new_tab_id();
        let sub = cx.observe(&view, |_, _, cx| cx.notify());
        self.settings_tabs.push(SettingsTab { id, collection: path.collection().to_string(), view: SettingsView::WebSocket(path.clone(), view), _sub: sub });
        self.active = Some(id);
        self.state_changed(cx);
    }

    fn on_settings_event(&mut self, id: u64, event: &SettingsEvent, cx: &mut Context<Self>) {
        let Some(collection) = self.settings_tabs.iter().find(|t| t.id == id).map(|t| t.collection.clone()) else { return };
        match event {
            SettingsEvent::DefaultChosen(name) => self.select_environment(&collection, Some(name.clone()), cx),
            SettingsEvent::Renamed { from, to } => {
                self.follow_environment(&collection, from, Some(to), cx);
                cx.emit(WorkbenchEvent::ProjectItems(ProjectItemChange::EnvironmentRenamed { collection, from: from.clone(), to: to.clone() }));
            }
            SettingsEvent::Deleted(name) => {
                self.follow_environment(&collection, name, None, cx);
                cx.emit(WorkbenchEvent::ProjectItems(ProjectItemChange::EnvironmentDeleted { collection, name: name.clone() }));
            }
            SettingsEvent::Changed => {
                self.refresh_environment(cx);
                cx.notify();
            }
        }
    }

    /// Writes what is still waiting in any settings tab.
    pub(crate) fn flush_settings(&mut self, cx: &mut Context<Self>) {
        for tab in &self.settings_tabs {
            tab.save_now(cx);
        }
    }

    /// True when `id` was a settings tab (now closed).
    pub(crate) fn close_settings_tab(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.settings_tabs.iter().position(|t| t.id == id) else { return false };
        let tab = self.settings_tabs.remove(index);
        tab.save_now(cx);
        if self.active == Some(id) {
            self.active = self.settings_tabs.last().map(|t| t.id).or_else(|| self.tabs.last().map(|t| t.id));
        }
        self.state_changed(cx);
        self.tell_if_last(cx);
        true
    }

    /// Settings tabs follow the workspace: gone collections close, the others reload.
    pub(crate) fn sync_settings_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let gone: Vec<u64> = self.settings_tabs.iter().filter(|t| !t.exists(&ws)).map(|t| t.id).collect();
        for id in gone {
            // Nothing left to save into.
            self.settings_tabs.retain(|t| t.id != id);
            if self.active == Some(id) {
                self.active = self.tabs.last().map(|t| t.id).or_else(|| self.settings_tabs.last().map(|t| t.id));
            }
        }
        for tab in &self.settings_tabs {
            match &tab.view {
                SettingsView::Collection(view) => view.update(cx, |view, cx| view.reload_if_changed(window, cx)),
                SettingsView::Folder(_, view) => view.update(cx, |view, cx| view.reload_if_changed(window, cx)),
                SettingsView::Run(_, view) => view.update(cx, |view, cx| view.reload_plan(cx)),
                // Written by its own tab only.
                SettingsView::WebSocket(..) => {}
            }
        }
    }

    pub(super) fn render_settings_tab_buttons(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let tk = tokens(cx);
        self.settings_tabs
            .iter()
            .map(|tab| {
                let id = tab.id;
                let active = self.active == Some(id);
                h_flex()
                    .id(("settings-tab", id as usize))
                    .flex_none()
                    .h_full()
                    .max_w(px(240.))
                    .items_center()
                    .gap(space::SM)
                    .pl(space::LG)
                    .pr(space::SM)
                    .relative()
                    .border_r_1()
                    .border_color(tk.border)
                    .cursor_pointer()
                    .when(active, |d| d.bg(tk.canvas).child(self.active_tab_line(cx)))
                    .when(!active, |d| d.text_color(tk.text_secondary).hover(|s| s.bg(tk.hover)))
                    .child(div().flex_none().child(button_icon(tab.icon(), icon::SM)))
                    .child(div().min_w_0().truncate().child(tab.title()))
                    .child(ui_icon_button(("settings-tab-close", id as usize), "close", IconButtonVariant::Ghost, ButtonSize::Sm, false, false, cx).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.request_close_tab(id, cx);
                    })))
                    .on_click(cx.listener(move |this, _, _, cx| this.activate_tab(id, cx)))
            })
            .collect()
    }
}
