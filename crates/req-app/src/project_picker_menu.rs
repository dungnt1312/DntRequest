//! Choosing the project of a panel: the picker on top of the sidebar, and the menu it shares with the one in the
//! panel's context bar: projects of the other panels, recent projects, another folder, Explorer.

use crate::app_commands::{CommandId, with_shortcut};
use crate::app_root::AppRoot;
use crate::design_tokens::{control, space, tokens};
use crate::open_projects::project_name;
use crate::saved_editor_panels::saved_panels_of;
use crate::ui::ui_context_menu::{ContextMenu, MenuItem};
use crate::ui::ui_picker_chip::ui_picker_chip;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use req_core::editor_panel_id::EditorPanelId;
use req_core::project_ref::ProjectKey;
use std::path::{Path, PathBuf};

/// Of both pickers.
pub(crate) fn project_tip(dir: &Path) -> String {
    with_shortcut(&format!("Project folder: {}", dir.display()), CommandId::OpenWorkspace)
}

impl AppRoot {
    /// The native folder picker, then the switch of panel `id`.
    pub(crate) fn pick_project_folder(&mut self, id: EditorPanelId, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Open project folder".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(dir) = paths.into_iter().next() else { return };
            this.update_in(cx, |root, window, cx| root.switch_project(id, &dir, window, cx)).ok();
        })
        .detach();
    }

    /// The menu that changes the project of panel `id`.
    pub(crate) fn open_project_menu(&mut self, id: EditorPanelId, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let root = cx.entity().downgrade();
        let mut saved = saved_panels_of(&self.prefs);
        let Some(current) = saved.get_mut(id).map(|panel| PathBuf::from(&panel.project.dir)) else { return };
        let mut items = vec![MenuItem::new(project_name(&current), |_, _| {}).hint("open now").disabled(true)];
        // Those of the other panels are not among the recent ones, unless they were left in a panel too.
        let mut listed = vec![ProjectKey::of_dir(&current)];
        for dir in saved.panels.iter().map(|panel| &panel.project.dir).chain(self.prefs.recent_workspaces.iter().map(|recent| &recent.dir)) {
            let (dir, root) = (PathBuf::from(dir), root.clone());
            if listed.contains(&ProjectKey::of_dir(&dir)) {
                continue;
            }
            listed.push(ProjectKey::of_dir(&dir));
            let parent = dir.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let row = MenuItem::new(project_name(&dir), move |window, cx| {
                root.update(cx, |root, cx| root.switch_project(id, &dir, window, cx)).ok();
            });
            items.push(row.hint(parent));
        }
        items.push(MenuItem::Separator);
        items.push(MenuItem::new("Open project folder…", move |window, cx| {
            root.update(cx, |root, cx| root.pick_project_folder(id, window, cx)).ok();
        }));
        items.push(MenuItem::new("Show in Explorer", move |_, cx| cx.open_with_system(&current)));
        // Below the picker that was clicked.
        let position = position + point(px(0.), px(control::SM / 2.));
        let menu = cx.new(|cx| ContextMenu::new(position, items, window, cx));
        self.mark_project_menu(id, true, cx);
        let sub = cx.subscribe(&menu, move |root, _, _: &DismissEvent, cx| {
            root.project_menu = None;
            root.mark_project_menu(id, false, cx);
            cx.notify();
        });
        self.project_menu = Some((menu, sub));
        cx.notify();
    }

    /// The picker in the panel shows no tooltip over its open menu.
    fn mark_project_menu(&self, id: EditorPanelId, open: bool, cx: &mut Context<Self>) {
        if let Some(panel) = self.panels.get(id) {
            panel.workbench.update(cx, |workbench, cx| {
                workbench.project_menu_open = open;
                cx.notify();
            });
        }
    }

    /// On top of the collection tree: the project of the focused panel, whose tree is below.
    pub(crate) fn render_sidebar_project(&self, cx: &mut Context<Self>) -> Div {
        let tk = tokens(cx);
        let dir = self.prefs.workspace_dir();
        let tip = project_tip(&dir);
        let picker = ui_picker_chip("sidebar-project", "folder", project_name(&dir), None, cx)
            .w_full()
            .max_w_full()
            .when(self.project_menu.is_none(), |d| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
            .on_click(cx.listener(|root, event: &ClickEvent, window, cx| root.open_project_menu(root.panels.focused_id(), event.position(), window, cx)));
        div().flex_none().px(space::MD).pt(space::MD).border_r_1().border_color(tk.border).bg(tk.surface).child(picker)
    }
}