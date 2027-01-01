//! Finding tabs and tables, and closing the small layers over the editor.

use super::key_value_table::{KvTable, TableKind};
use super::request_tab::{RequestTab, ResponseState};
use super::closed_tabs::{ClosedTab, Stack};
use super::{PanelPlace, Workbench, WorkbenchEvent};
use gpui_kit::{App, Context};
use req_core::http_request_sender::ResponseData;
use req_core::project_ref::ProjectKey;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// For a new tab of any kind. No two workbenches share an id: elements, drags and late results are told apart by it.
pub(super) fn new_tab_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Workbench {
    pub(crate) fn active_tab(&self) -> Option<&RequestTab> {
        self.tabs.iter().find(|t| Some(t.id) == self.active)
    }

    pub(crate) fn project_key(&self) -> ProjectKey {
        ProjectKey::of_dir(&self.dir)
    }

    pub(crate) fn tab_count(&self) -> usize {
        self.tabs.len() + self.settings_tabs.len()
    }

    /// Without a tab of any kind.
    pub(crate) fn is_empty(&self) -> bool {
        self.tab_count() == 0
    }

    /// After the user closed a tab, or moved it to another panel.
    pub(crate) fn tell_if_last(&self, cx: &mut Context<Self>) {
        if self.is_empty() {
            cx.emit(WorkbenchEvent::LastTabClosed);
        }
    }

    pub(crate) fn set_place(&mut self, place: PanelPlace, cx: &mut Context<Self>) {
        if self.place == place {
            return;
        }
        self.place = place;
        if place == PanelPlace::Other {
            // The window is called after another one from now on.
            self.window_title.clear();
        }
        cx.notify();
    }

    pub(crate) fn take_closed_tabs(&mut self) -> Stack<ClosedTab> {
        std::mem::take(&mut self.closed)
    }

    pub(crate) fn add_closed_tabs(&mut self, newer: Stack<ClosedTab>) {
        self.closed.append(newer);
    }

    pub(crate) fn tab(&self, id: u64) -> Option<&RequestTab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub(crate) fn tab_mut(&mut self, id: u64) -> Option<&mut RequestTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// The active tab's request line with its response, or why there is none ("Attach last
    /// response" of the chat, which masks it before it is sent anywhere).
    pub(crate) fn last_response(&self, cx: &App) -> Option<(String, Result<Arc<ResponseData>, String>)> {
        let tab = self.active_tab()?;
        let outcome = match &tab.response {
            ResponseState::Done => Ok(tab.response_panel.read(cx).shown.as_ref()?.data.clone()),
            ResponseState::Failed { public, .. } => Err(public.clone()),
            ResponseState::Blocked { reason, .. } | ResponseState::Denied(reason) => Err(reason.clone()),
            ResponseState::Empty | ResponseState::Sending => return None,
        };
        let name = tab.path.as_ref().map_or("unsaved draft", |p| p.as_str());
        Some((format!("Request: {name} ({} {})", tab.method, tab.saved.url), outcome))
    }

    pub(super) fn table(tab: &RequestTab, kind: TableKind) -> &KvTable {
        match kind {
            TableKind::Params => &tab.params,
            TableKind::Path => &tab.path_variables,
            TableKind::Headers => &tab.headers,
            TableKind::Form => &tab.form,
        }
    }

    pub(super) fn table_mut(tab: &mut RequestTab, kind: TableKind) -> &mut KvTable {
        match kind {
            TableKind::Params => &mut tab.params,
            TableKind::Path => &mut tab.path_variables,
            TableKind::Headers => &mut tab.headers,
            TableKind::Form => &mut tab.form,
        }
    }

    pub(crate) fn close_suggestions(&mut self, cx: &mut Context<Self>) {
        if self.suggest.take().is_some() {
            cx.notify();
        }
    }

    /// Esc: closes the topmost layer of the workbench; false when nothing was open.
    pub fn close_topmost_layer(&mut self, cx: &mut Context<Self>) -> bool {
        let overlays = self.suggest.take().is_some() | self.hover.take().is_some();
        let open = overlays || self.modal.is_some() || self.env_menu_open || self.method_menu_open;
        if !overlays && self.modal.take().is_none() {
            self.env_menu_open = false;
            self.method_menu_open = false;
        }
        cx.notify();
        open
    }
}
