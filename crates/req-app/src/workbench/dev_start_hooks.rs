//! Dev aids for screenshots (debug builds only): `REQ_STUDIO_DEV_*` variables act once, on the first workbench of
//! the run.

use super::Workbench;
use gpui_kit::*;
use std::sync::atomic::{AtomicBool, Ordering};

impl Workbench {
    pub(super) fn run_dev_start_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        static DONE: AtomicBool = AtomicBool::new(false);
        if !cfg!(debug_assertions) || DONE.swap(true, Ordering::Relaxed) {
            return;
        }
        // REQ_STUDIO_DEV_SEND=1 sends the active request.
        if std::env::var("REQ_STUDIO_DEV_SEND").is_ok_and(|v| v == "1") {
            self.send_active_tab(window, cx);
        }
        // REQ_STUDIO_DEV_IMPORT=<file> opens the import of that file, without the native picker.
        if let Some(file) = std::env::var_os("REQ_STUDIO_DEV_IMPORT") {
            self.open_import_file(file.into(), window, cx);
        }
        // REQ_STUDIO_DEV_PASTE_URL=<file> gives its text to the paste hook of the URL field, without the clipboard.
        if let (Some(file), Some(id)) = (std::env::var_os("REQ_STUDIO_DEV_PASTE_URL"), self.active) {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            self.paste_into_url(id, &ClipboardItem::new_string(text), window, cx);
        }
    }
}