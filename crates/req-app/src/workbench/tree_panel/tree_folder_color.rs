//! "Color…" of a folder or collection: a menu of the colours, each shown on the icon it is for.

use super::TreePanel;
use crate::design_tokens::{folder_color, tokens};
use crate::ui::ui_context_menu::MenuItem;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::folder_colors::{FOLDER_COLOR_NAMES, FolderColors, set_folder_color};
use req_core::item_path::ItemPath;

impl TreePanel {
    /// Where the menu it was chosen from had been.
    pub(super) fn open_color_menu(&mut self, folder: ItemPath, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.colors.of(&folder).and_then(|name| FOLDER_COLOR_NAMES.into_iter().find(|known| *known == name));
        let choices = std::iter::once(None).chain(FOLDER_COLOR_NAMES.into_iter().map(Some));
        let items: Vec<MenuItem> = choices
            .map(|color| {
                let folder = folder.clone();
                let tint = color.and_then(folder_color).unwrap_or(tokens(cx).text_secondary);
                Self::item(color.unwrap_or("Default"), cx, move |this, _, cx| this.set_color(&folder, color, cx)).icon("folder").tint(tint).checked(color == current)
            })
            .collect();
        self.open_menu(position, items, window, cx);
    }

    /// The trees of other panels follow with their next look for changes.
    fn set_color(&mut self, folder: &ItemPath, color: Option<&str>, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        match set_folder_color(ws, folder, color) {
            Ok(()) => self.colors = FolderColors::load(ws),
            Err(err) => ui_toast::show(Toast::error(format!("Couldn't save the color: {err:#}")), cx),
        }
        cx.notify();
    }
}
