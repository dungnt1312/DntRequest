//! Creating things: the name prompt's result (new request / folder),
//! duplicating a request, importing a cURL command.

use super::Workbench;
use super::modals::NamePurpose;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::item_path::ItemPath;
use req_core::request_model::RequestDoc;
use req_core::save_destination::free_name;

impl Workbench {
    /// Applies the name typed in the name prompt. `Err` is shown under the input.
    pub(crate) fn apply_name(&mut self, purpose: NamePurpose, typed: &str, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let ws = self.workspace.clone().ok_or_else(|| anyhow::anyhow!("the workspace folder isn't open"))?;
        let under = |parent: &Option<ItemPath>, typed: &str| match parent {
            Some(parent) => parent.join(typed),
            None => ItemPath::parse(typed),
        };
        match purpose {
            NamePurpose::NewRequest { parent } => {
                let path = under(&parent, typed)?;
                anyhow::ensure!(!ws.exists(&path), "{path} already exists");
                ws.write_request(&path, &RequestDoc::new_inheriting())?;
                self.reload_lists(cx);
                self.tree_panel.update(cx, |tree, cx| tree.select(path.clone(), false, cx));
                self.open_request(&path, true, window, cx);
            }
            NamePurpose::NewWebSocket { parent } => {
                let path = under(&parent, typed)?;
                anyhow::ensure!(!ws.exists(&path), "{path} already exists");
                ws.write_websocket(&path, &Default::default())?;
                self.reload_lists(cx);
                self.tree_panel.update(cx, |tree, cx| tree.select(path.clone(), false, cx));
                self.open_websocket(&path, window, cx);
            }
            NamePurpose::NewFolder { parent } => {
                let path = under(&parent, typed)?;
                anyhow::ensure!(!ws.exists(&path), "{path} already exists");
                ws.create_folder(&path)?;
                self.reload_lists(cx);
                self.tree_panel.update(cx, |tree, cx| tree.select(path, true, cx));
            }
        }
        self.modal = None;
        cx.emit(super::WorkbenchEvent::StateChanged);
        cx.notify();
        Ok(())
    }

    /// Copies a request next to itself as "<name> copy" (" copy 2", ...) and opens the copy.
    pub(crate) fn duplicate_request(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let result = (|| {
            let websocket = ws.is_websocket(path).then(|| ws.read_websocket(path)).transpose()?;
            let doc = if websocket.is_none() { ws.read_request(path)? } else { RequestDoc::default() };
            let copy = free_name(&ws, path.parent().as_ref(), path.name())?;
            match &websocket {
                Some(websocket) => ws.write_websocket(&copy, websocket)?,
                None => ws.write_request(&copy, &doc)?,
            }
            anyhow::Ok(copy)
        })();
        match result {
            Ok(copy) => {
                self.reload_lists(cx);
                self.open_request(&copy, true, window, cx);
            }
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
    }

    /// Import window › "Create request from cURL": the parsed request opens as a draft tab.
    pub(crate) fn import_curl_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let doc = req_core::curl_command::parse_curl(text)?;
        self.modal = None;
        self.open_draft(doc, window, cx);
        Ok(())
    }
}
