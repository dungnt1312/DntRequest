//! Unsaved tabs survive a restart: written a moment after the last change (and on quit), read back
//! at start-up with their dirty state. The file format is `req_core::draft_store`.

use super::Workbench;
use super::tab_lifecycle::empty_like;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::app_paths::app_data_dir;
use req_core::draft_store::{Draft, DraftStore};
use req_core::editor_panel_id::EditorPanelId;
use req_core::item_path::ItemPath;
use req_core::workspace_store::Workspace;
use std::time::Duration;

/// Pause after the last change before the drafts are written.
const QUIET: Duration = Duration::from_millis(400);

pub(super) struct Drafts {
    store: Option<DraftStore>,
    /// Whose entries of the file these are.
    panel: EditorPanelId,
    /// Bumped per change; only the newest pending write runs.
    generation: u64,
    /// What the file holds, to skip writes that change nothing.
    written: Vec<Draft>,
    failed: bool,
}

impl Drafts {
    pub(super) fn open(workspace: Option<&Workspace>, panel: EditorPanelId) -> Self {
        let store = workspace.map(|ws| DraftStore::new(&app_data_dir(), ws.root()));
        Self { store, panel, generation: 0, written: Vec::new(), failed: false }
    }
}

/// The tab that takes a draft of `path`: an open one, unless another draft is in it already.
fn free_tab<'a>(mut tabs: impl Iterator<Item = (u64, Option<&'a ItemPath>, bool)>, path: &ItemPath) -> Option<u64> {
    tabs.find(|(_, open, dirty)| *open == Some(path) && !dirty).map(|(id, ..)| id)
}

impl Workbench {
    pub(crate) fn panel_id(&self) -> EditorPanelId {
        self.drafts.panel
    }

    fn drafts_now(&self, cx: &App) -> Vec<Draft> {
        self.tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.dirty)
            .map(|(index, tab)| Draft {
                panel: Some(self.drafts.panel),
                path: tab.path.as_ref().map(|p| p.as_str().to_string()),
                doc: tab.to_doc(cx),
                base: tab.path.is_some().then(|| tab.saved.clone()),
                index,
                active: self.active == Some(tab.id),
            })
            .collect()
    }

    pub(crate) fn save_drafts(&mut self, cx: &App) -> anyhow::Result<()> {
        let drafts = self.drafts_now(cx);
        let Some(store) = &self.drafts.store else {
            return if drafts.is_empty() { Ok(()) } else { Err(anyhow::anyhow!("the workspace folder isn't open")) };
        };
        if drafts != self.drafts.written {
            store.save_panel(self.drafts.panel, &drafts)?;
            self.drafts.written = drafts;
        }
        Ok(())
    }

    /// The panel goes on with another project: what is unsaved here waits for whoever opens this one again.
    pub(super) fn release_drafts(&mut self) -> anyhow::Result<()> {
        // A write still pending would claim them back.
        self.drafts.generation += 1;
        self.drafts.store.as_ref().map_or(Ok(()), |store| store.release(self.drafts.panel))
    }

    pub(super) fn schedule_draft_save(&mut self, cx: &mut Context<Self>) {
        self.drafts.generation += 1;
        let generation = self.drafts.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUIET).await;
            this.update(cx, |this, cx| {
                if this.drafts.generation != generation {
                    return;
                }
                match this.save_drafts(cx) {
                    Ok(()) => this.drafts.failed = false,
                    // Said once, not after every keystroke.
                    Err(err) if !this.drafts.failed => {
                        this.drafts.failed = true;
                        ui_toast::show(Toast::error(format!("{err:#}")), cx);
                    }
                    Err(_) => {}
                }
            })
            .ok();
        })
        .detach();
    }

    /// Puts the saved drafts over the tabs opened from the last session. `others`: the panels that show the same folder.
    pub(super) fn restore_drafts(&mut self, others: &[EditorPanelId], window: &mut Window, cx: &mut Context<Self>) {
        let open = [others, &[self.drafts.panel]].concat();
        let Some(loaded) = self.drafts.store.as_ref().map(|store| store.claim(self.drafts.panel, &open)) else { return };
        let drafts = match loaded {
            Ok(restored) => {
                if restored.lost_credentials > 0 {
                    let text = format!("The auth fields of {} unsaved request(s) could not be decrypted and are empty now. Fill them in again.", restored.lost_credentials);
                    ui_toast::show(Toast::error(text), cx);
                }
                restored.drafts
            }
            Err(err) => return ui_toast::show(Toast::error(format!("{err:#}")), cx),
        };
        self.drafts.written = drafts.clone();
        let mut active = None;
        for draft in drafts {
            let path = draft.path.as_deref().and_then(|p| ItemPath::parse(p).ok());
            let on_disk = path.as_ref().and_then(|p| self.workspace.as_ref()?.read_request(p).ok());
            let id = match (path, on_disk) {
                (Some(path), Some(on_disk)) => {
                    let open = free_tab(self.tabs.iter().map(|t| (t.id, t.path.as_ref(), t.dirty)), &path);
                    let id = open.unwrap_or_else(|| {
                        let mut tab = self.build_tab(Some(path.clone()), on_disk.clone(), window, cx);
                        self.find_waiting_captures(&mut tab);
                        let id = tab.id;
                        self.tabs.insert(draft.index.min(self.tabs.len()), tab);
                        id
                    });
                    let changed = draft.base.as_ref().is_some_and(|base| *base != on_disk);
                    self.replace_tab_doc(id, draft.doc, window, cx);
                    if let Some(base) = &draft.base {
                        // The draft may hold a capture that has left the file since.
                        self.add_waiting_captures(id, &path, base);
                    }
                    if let Some(tab) = self.tab_mut(id) {
                        tab.changed_on_disk = changed;
                    }
                    id
                }
                // Never saved, or its file is gone: a draft again.
                _ => {
                    let mut tab = self.build_tab(None, draft.doc, window, cx);
                    tab.saved = empty_like(&tab.to_doc(cx));
                    tab.dirty = tab.to_doc(cx) != tab.saved;
                    let id = tab.id;
                    self.tabs.insert(draft.index.min(self.tabs.len()), tab);
                    id
                }
            };
            if draft.active {
                active = Some(id);
            }
        }
        self.active = active.or(self.active).or_else(|| self.tabs.first().map(|t| t.id));
        self.scroll_to_active_tab();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::free_tab;
    use req_core::item_path::ItemPath;

    #[test]
    fn a_second_draft_of_a_request_does_not_replace_the_first() {
        let (orders, metrics) = (ItemPath::parse("shop/orders").unwrap(), ItemPath::parse("shop/metrics").unwrap());
        let clean = [(1, None, false), (2, Some(&metrics), false), (3, Some(&orders), false)];
        assert_eq!(free_tab(clean.into_iter(), &orders), Some(3));
        let first_restored = [(3, Some(&orders), true)];
        assert_eq!(free_tab(first_restored.into_iter(), &orders), None);
        assert_eq!(free_tab([(3, Some(&orders), true), (4, Some(&orders), false)].into_iter(), &orders), Some(4));
    }
}