//! At start-up: moves environments of the old workspace-level layout into the collections, off
//! the UI thread, and says so only when something moved.

use super::Workbench;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::environment_migration::migrate_with_preferred;

fn counted(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl Workbench {
    pub(super) fn migrate_environments(&self, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else { return };
        // Still in the file at the first start of a version that no longer writes it.
        let preferred = crate::ui_prefs::UiPrefs::load().old_environment;
        let task = cx.background_spawn(async move { migrate_with_preferred(&ws, ws.data_dir(), preferred.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(report) if report.environments.is_empty() => {}
                Ok(report) => {
                    let (moved, into) = (counted(report.environments.len(), "environment"), counted(report.collections.len(), "collection"));
                    ui_toast::show(Toast::info(format!("Moved {moved} into {into}. Add allowed hosts before sending secrets.")), cx);
                    this.reload_lists(cx);
                }
                Err(err) => ui_toast::show(Toast::error(format!("Couldn't move the old environments: {err:#}")), cx),
            })
            .ok();
        })
        .detach();
    }
}
