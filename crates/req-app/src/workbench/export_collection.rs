//! "Export as Postman collection": asks where to save, then writes the file in the background.
//! Secrets are exported by name with an empty value.

use super::Workbench;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::app_paths::{default_workspace_dir, write_file_atomic};
use req_core::postman_collection_export::export_postman_v21;

impl Workbench {
    pub(super) fn export_collection(&mut self, collection: &str, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        let environment = self.selected_environment(collection);
        let collection = collection.to_string();
        let folder = default_workspace_dir().parent().map_or_else(default_workspace_dir, |documents| documents.to_path_buf());
        let picked = cx.prompt_for_new_path(&folder, Some(&format!("{collection}.postman_collection.json")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(file))) = picked.await else { return };
            let result = cx
                .background_spawn(async move {
                    let export = export_postman_v21(&ws, &collection, environment.as_deref())?;
                    write_file_atomic(&file, serde_json::to_string_pretty(&export.json)?.as_bytes()).map_err(|e| anyhow::anyhow!("couldn't write {}: {e}", file.display()))?;
                    anyhow::Ok((format!("Exported {collection} ({} request(s)), secrets by name only", export.requests), export.notes))
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok((title, notes)) => this.show_import_report(title, notes, cx),
                Err(err) => ui_toast::show(Toast::error(format!("Couldn't export: {err:#}")), cx),
            })
            .ok();
        })
        .detach();
    }
}
