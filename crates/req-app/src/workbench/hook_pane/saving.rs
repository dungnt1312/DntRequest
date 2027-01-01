//! After the user saved: what was typed here over a text that was approved, or over none, is the user's own and needs no
//! second yes. The rule itself is in `req_core::hook_approvals`.

use anyhow::{Context as _, Result};
use req_core::capture_approvals::save_folder_settings;
use req_core::folder_settings::FolderSettings;
use req_core::hook_approvals::hooks_saved_by_user;
use req_core::hook_editor_state::{HookTexts, SLOTS};
use req_core::item_path::ItemPath;
use req_core::request_hooks::{HookPlace, HookSlot};
use req_core::workspace_store::Workspace;

/// `item` was written with `now`; its tab was filled with `start`.
pub(crate) fn approve_typed(ws: &Workspace, item: &ItemPath, is_request: bool, start: &HookTexts, now: &HookTexts) -> Result<()> {
    // A request outside of any collection has no vault.
    if is_request && item.parent().is_none() {
        return Ok(());
    }
    for slot in SLOTS.into_iter().filter(|slot| is_request || *slot != HookSlot::Skip) {
        let place = if is_request { HookPlace::request(item, slot) } else { HookPlace::folder(item, slot) };
        hooks_saved_by_user(ws, item.collection(), &place, &start.text(slot), &now.text(slot))?;
    }
    Ok(())
}

/// Only the hooks: everything else stays as it is in the file at this moment.
pub(super) fn save_folder(ws: &Workspace, folder: &ItemPath, start: &HookTexts, now: &HookTexts) -> Result<()> {
    let settings = ws.read_folder_settings(folder)?;
    save_folder_settings(ws, folder, &FolderSettings { hooks: now.hooks.clone(), ..settings })?;
    approve_typed(ws, folder, false, start, now).context("the hooks are saved, but they wait for your review")
}

#[cfg(test)]
mod tests {
    use super::{approve_typed, save_folder};
    use req_core::folder_settings::FolderSettings;
    use req_core::hook_editor_state::{HookTexts, KnownHooks};
    use req_core::item_path::ItemPath;
    use req_core::request_hooks::Hooks;
    use req_core::request_model::RequestDoc;
    use req_core::workspace_store::Workspace;

    fn texts(before: &str) -> HookTexts {
        HookTexts { hooks: Hooks { before: before.into(), after: String::new(), ..Default::default() }, skip: Vec::new() }
    }

    /// A workspace of its own with the vault of this user, gone afterwards.
    fn with_workspace(name: &str, check: impl FnOnce(&Workspace)) {
        let dir = std::env::temp_dir().join(format!("req-hook-saving-{}-{name}", std::process::id()));
        let ws = Workspace::open(dir.join("workspace")).unwrap().with_data_dir(dir.join("data"));
        std::fs::create_dir_all(ws.root().join("shop/auth")).unwrap();
        check(&ws);
        std::fs::remove_dir_all(dir).ok();
    }

    /// The tab was filled with `start`, holds `now` and is saved. How many hooks wait then.
    fn waiting_after(ws: &Workspace, start: &str, now: &str) -> usize {
        let item = ItemPath::parse("shop/auth/login").unwrap();
        let doc = RequestDoc { hooks: texts(now).hooks, ..Default::default() };
        ws.write_request(&item, &doc).unwrap();
        approve_typed(ws, &item, true, &texts(start), &texts(now)).unwrap();
        KnownHooks::of_request(ws, &item).unwrap().waiting(&texts(now)).len()
    }

    #[test]
    fn saving_typed_text_approves_it() {
        with_workspace("typed", |ws| {
            assert_eq!(waiting_after(ws, "", "a()"), 0);
            assert_eq!(waiting_after(ws, "a()", "b()"), 0, "over an approved one");
            assert_eq!(waiting_after(ws, "b()", ""), 0, "deleting it is a decision too");
        });
    }

    #[test]
    fn saving_over_a_waiting_script_keeps_it_waiting() {
        with_workspace("waiting", |ws| {
            assert_eq!(waiting_after(ws, "steal()", "steal() // mine"), 1);
            assert_eq!(waiting_after(ws, "steal()", "steal()"), 1);
        });
    }

    #[test]
    fn saving_the_hooks_of_a_folder_keeps_its_other_settings() {
        with_workspace("folder", |ws| {
            for folder in ["shop", "shop/auth"].map(|path| ItemPath::parse(path).unwrap()) {
                // Written by somebody else while the hooks were typed.
                ws.write_folder_settings(&folder, &FolderSettings { base_url: "https://shop.test".into(), ..Default::default() }).unwrap();
                save_folder(ws, &folder, &texts(""), &texts("sign()")).unwrap();
                let saved = ws.read_folder_settings(&folder).unwrap();
                assert_eq!((saved.base_url.as_str(), saved.hooks.before.as_str()), ("https://shop.test", "sign()"));
                assert!(KnownHooks::of_folder(ws, &folder).unwrap().waiting(&texts("sign()")).is_empty());
            }
        });
    }
}
