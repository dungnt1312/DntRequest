//! The "…" menu of a panel: refresh now, edit, duplicate, delete (with "Undo").

use super::DashboardView;
use super::panel_editor::EditorStart;
use crate::ui::ui_context_menu::{ContextMenu, MenuItem};
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::dashboard_panel_store::{Panel, PanelRef, delete_panel, free_panel_name, load_panel, save_panel};
use req_core::schedule_runner::JobId;
use req_core::value_panel_approvals::{panel_waits, save_panel_of_user};
use req_core::workspace_store::Workspace;

/// A copy of a panel, or one that is brought back, is no more confirmed than the panel was: nobody has read it now.
fn save_again(ws: &Workspace, id: &PanelRef, panel: &Panel, waits: bool) -> anyhow::Result<()> {
    if waits { save_panel(ws, id, panel) } else { save_panel_of_user(ws, id, panel) }
}

impl DashboardView {
    pub(super) fn open_menu(&mut self, id: PanelRef, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let item = |label: &'static str, run: fn(&mut Self, PanelRef, &mut Window, &mut Context<Self>)| {
            let (this, id) = (this.clone(), id.clone());
            MenuItem::new(label, move |window, cx| {
                this.update(cx, |this, cx| run(this, id.clone(), window, cx)).ok();
            })
        };
        let sends = !self.cards.iter().any(|card| card.id == id && card.values.is_some());
        let items = vec![
            item(if sends { "Refresh now" } else { "Send request now" }, |this, id, _, cx| {
                if let Some(ws) = &this.workspace {
                    crate::schedule_service::run_now(ws, JobId::Panel(id), cx);
                }
            }),
            item("Edit", |this, id, window, cx| this.open_editor(EditorStart::Edit(id), window, cx)),
            item("Duplicate", |this, id, _, cx| this.duplicate_panel(id, cx)),
            MenuItem::Separator,
            item("Delete", |this, id, _, cx| this.delete_panel(id, cx)).danger(),
        ];
        let menu = cx.new(|cx| ContextMenu::new(position, items, window, cx));
        let sub = cx.subscribe(&menu, |this, menu, _: &DismissEvent, cx| {
            if this.menu.as_ref().is_some_and(|(open, _)| *open == menu) {
                this.menu = None;
                cx.notify();
            }
        });
        self.menu = Some((menu, sub));
        cx.notify();
    }

    fn duplicate_panel(&mut self, id: PanelRef, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let copied = load_panel(ws, &id).and_then(|mut panel| {
            let waits = panel_waits(ws, &id, &panel)?;
            panel.title = format!("{} copy", panel.title);
            let copy = free_panel_name(ws, &id.collection, &format!("{} copy", id.name))?;
            save_again(ws, &copy, &panel, waits)
        });
        if let Err(err) = copied {
            ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        self.reload(cx);
    }

    fn delete_panel(&mut self, id: PanelRef, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        // A damaged file has no copy to bring back.
        let kept = load_panel(&ws, &id).ok().map(|panel| (panel_waits(&ws, &id, &panel).unwrap_or(true), panel));
        if let Err(err) = delete_panel(&ws, &id) {
            return ui_toast::show(Toast::error(format!("{err:#}")), cx);
        }
        let mut toast = Toast::success(format!("Deleted panel {}", id.name));
        if let Some((waits, panel)) = kept {
            let this = cx.entity().downgrade();
            toast = toast.action("Undo", move |_, cx| {
                if let Err(err) = save_again(&ws, &id, &panel, waits) {
                    ui_toast::show(Toast::error(format!("Couldn't undo: {err:#}")), cx);
                }
                this.update(cx, |this, cx| this.reload(cx)).ok();
            });
        }
        ui_toast::show(toast, cx);
        self.reload(cx);
    }
}
