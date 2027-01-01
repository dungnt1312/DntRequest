//! The hooks of a request, a folder or a collection: the scripts before a request and after its answer, what waits for
//! the user's review, and everything that runs around it in order. One view for all three hosts. In a request it is a
//! part of the tab and saved with it; a folder's scripts are saved with their own button, since they run for every
//! request below and half of one would too.
//!
//! What may run unsaved is decided in `req_core::hook_editor_state`: this view keeps the text it was filled with
//! (`start`) beside the one in its editors.

mod editors;
mod imported_scripts;
mod run_order_table;
mod saving;
mod waiting_banner;

pub(super) use saving::approve_typed;

use crate::design_tokens::space;
use crate::hook_review_box::HookReviewBox;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::component::input::EditorState;
use gpui_kit::component::v_flex;
use gpui_kit::*;
use imported_scripts::ImportedView;
use req_core::hook_editor_state::{HookTexts, KnownHooks, RunState, RunsRow, SLOTS};
use req_core::hook_review::ShownHook;
use req_core::item_path::ItemPath;
use req_core::request_hooks::{HookPlace, HookSlot};
use req_core::workspace_store::Workspace;

pub(crate) enum HookPaneEvent {
    /// Something was typed or a switch turned.
    Edited,
    /// The folder a hook is inherited from.
    OpenFolder(ItemPath),
}

impl EventEmitter<HookPaneEvent> for HookPane {}

pub(crate) struct HookPane {
    workspace: Option<Workspace>,
    is_request: bool,
    /// `None` = a request that is saved nowhere.
    item: Option<ItemPath>,
    /// What it was filled with, or saved last.
    start: HookTexts,
    before: Entity<EditorState>,
    after: Entity<EditorState>,
    /// Which of the two is on screen: `Before` or `After`.
    shown: HookSlot,
    skip: Vec<String>,
    imported: Vec<ImportedView>,
    /// `None` = the files or the vault cannot be read (`problem`), so nothing counts as approved.
    known: Option<KnownHooks>,
    problem: Option<SharedString>,
    /// From here to `rows`: what follows from the fields above.
    waiting: Vec<ShownHook>,
    unsaved: Vec<HookSlot>,
    rows: Vec<RunsRow>,
    /// The one whose text is shown.
    opened: Option<Entity<HookReviewBox>>,
    _opened_sub: Option<Subscription>,
    /// A folder's file got other hooks while something was typed here.
    file_changed: bool,
    /// Told by the host before it draws.
    width: f32,
    focus: FocusHandle,
    _subs: [Subscription; 2],
}

impl HookPane {
    pub fn new(workspace: Option<Workspace>, is_request: bool, item: Option<ItemPath>, texts: HookTexts, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (before, before_sub) = Self::editor(&texts.hooks.before, window, cx);
        let (after, after_sub) = Self::editor(&texts.hooks.after, window, cx);
        let skip = texts.skip.clone();
        let imported = Self::views_of(&texts.hooks.imported, cx);
        // Not an empty editor in front of the only script.
        let shown = if texts.hooks.before.trim().is_empty() && !texts.hooks.after.trim().is_empty() { HookSlot::After } else { HookSlot::Before };
        let mut pane = Self {
            workspace,
            is_request,
            item: None,
            start: texts,
            before,
            after,
            shown,
            skip,
            imported,
            known: None,
            problem: None,
            waiting: Vec::new(),
            unsaved: Vec::new(),
            rows: Vec::new(),
            opened: None,
            _opened_sub: None,
            file_changed: false,
            width: 0.,
            focus: cx.focus_handle(),
            _subs: [before_sub, after_sub],
        };
        pane.refresh(item, cx);
        pane
    }

    /// Of a folder, or the collection itself. What cannot be read is a problem of its own, shown in the pane.
    pub fn of_folder(workspace: Workspace, folder: ItemPath, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hooks = workspace.read_folder_settings(&folder).map(|settings| settings.hooks).unwrap_or_default();
        Self::new(Some(workspace), false, Some(folder), HookTexts { hooks, skip: Vec::new() }, window, cx)
    }

    pub fn set_width(&mut self, width: f32, cx: &mut App) {
        self.width = width;
        if let Some(opened) = &self.opened {
            opened.update(cx, |opened, cx| opened.set_width(width, cx));
        }
        self.imported.iter().for_each(|imported| imported.set_width(width, cx));
    }

    pub fn start(&self) -> &HookTexts {
        &self.start
    }

    /// The same tab, built again in another panel or after it was closed: it goes on from what it was filled with then.
    pub fn go_on_from(&mut self, start: HookTexts, cx: &mut Context<Self>) {
        self.start = start;
        self.recount(cx);
    }

    /// What the editors hold.
    pub fn now(&self, cx: &App) -> HookTexts {
        let mut now = self.start.edited(&self.before.read(cx).value(), &self.after.read(cx).value(), &self.skip);
        now.hooks.imported = self.imported_texts();
        now
    }

    /// For `SendContext::unconfirmed_hooks` of a send with `sent`. When in doubt every slot: the gateway asks the vault.
    pub fn unconfirmed(&self, sent: &HookTexts) -> Vec<HookSlot> {
        self.known.as_ref().map_or_else(|| SLOTS.to_vec(), |known| known.unconfirmed(&self.start, sent))
    }

    /// Something here stops a send, or cannot be checked.
    pub fn needs_a_look(&self) -> bool {
        !self.waiting.is_empty() || !self.unsaved.is_empty() || self.problem.is_some()
    }

    /// How many hooks run around the request.
    pub fn count(&self) -> usize {
        self.rows.iter().filter(|row| row.state != RunState::Skipped).count()
    }

    /// Looks at the files and the vault again. `item` is where the hooks are by now: it may have been renamed.
    pub fn refresh(&mut self, item: Option<ItemPath>, cx: &mut Context<Self>) {
        self.item = item;
        let known = match (&self.workspace, &self.item) {
            (Some(ws), Some(item)) if self.is_request => KnownHooks::of_request(ws, item),
            (Some(ws), Some(folder)) => KnownHooks::of_folder(ws, folder),
            _ => Ok(KnownHooks::of_no_file()),
        };
        (self.known, self.problem) = match known {
            Ok(known) => (Some(known), None),
            Err(err) => (None, Some(format!("{err:#}").into())),
        };
        self.recount(cx);
    }

    fn recount(&mut self, cx: &mut Context<Self>) {
        let now = self.now(cx);
        (self.waiting, self.unsaved, self.rows) = match &self.known {
            Some(known) => (known.waiting(&now), known.to_save_first(&self.start, &now), known.runs_here(&self.start, &now)),
            None => Default::default(),
        };
        // An open text that changed is shown as it is now, and unread; one that needs no answer any more closes.
        if let Some(shown) = self.opened.as_ref().map(|opened| opened.read(cx).shown().clone())
            && !self.waiting.contains(&shown)
        {
            let again = self.waiting.iter().find(|hook| (&hook.item, &hook.waiting.place) == (&shown.item, &shown.waiting.place)).cloned();
            self.show_review(again, cx);
        }
        cx.notify();
    }

    /// The file has `texts` now, written from here.
    pub fn saved_at(&mut self, item: &ItemPath, texts: HookTexts, cx: &mut Context<Self>) {
        self.start = texts;
        self.file_changed = false;
        self.refresh(Some(item.clone()), cx);
    }

    /// A folder's hooks that were typed and not saved.
    pub fn is_unsaved(&self, cx: &App) -> bool {
        !self.is_request && self.now(cx) != self.start
    }

    /// Somebody may have written the file of the folder. Nothing typed here is lost.
    pub fn follow_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(self.item.clone(), cx);
        let Some(in_file) = self.known.as_ref().map(|known| known.in_file().clone()).filter(|in_file| !in_file.is_same_everywhere(&self.start)) else {
            self.file_changed &= self.known.is_none();
            return;
        };
        if self.is_unsaved(cx) {
            self.file_changed = true;
            cx.notify();
        } else {
            self.load(in_file, window, cx);
        }
    }

    #[cfg(test)]
    pub fn type_before(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.before.update(cx, |editor, cx| editor.insert(text.to_string(), window, cx));
    }

    fn load(&mut self, texts: HookTexts, window: &mut Window, cx: &mut Context<Self>) {
        self.before.update(cx, |editor, cx| editor.set_value(texts.hooks.before.clone(), window, cx));
        self.after.update(cx, |editor, cx| editor.set_value(texts.hooks.after.clone(), window, cx));
        self.imported = Self::views_of(&texts.hooks.imported, cx);
        self.start = texts;
        self.file_changed = false;
        self.recount(cx);
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(self.item.clone(), cx);
        if let Some(texts) = self.known.as_ref().map(|known| known.in_file().clone()) {
            self.load(texts, window, cx);
        }
    }

    /// "Save hooks" of a folder. An edit outside the app gives no sign, so it is looked for here: the first press shows the
    /// note about it, the next one writes over it.
    fn save_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(folder)) = (self.workspace.clone(), self.item.clone()) else { return };
        let now = self.now(cx);
        self.refresh(Some(folder.clone()), cx);
        let changed = self.known.as_ref().is_none_or(|known| !known.in_file().is_same_everywhere(&self.start));
        if changed && !std::mem::replace(&mut self.file_changed, true) {
            return ui_toast::show(Toast::error("Not saved: the hooks in the file changed meanwhile. Reload them, or save again to replace them."), cx);
        }
        let result = saving::save_folder(&ws, &folder, &self.start, &now);
        self.refresh(Some(folder.clone()), cx);
        // Written, even when the approval of it could not be stored.
        if self.known.as_ref().is_some_and(|known| known.in_file().is_same_everywhere(&now)) {
            self.start = now;
            self.file_changed = false;
            self.recount(cx);
        }
        match result {
            Ok(()) => ui_toast::show(Toast::success(format!("Saved the hooks of {folder}")), cx),
            Err(err) => ui_toast::show(Toast::error(format!("{err:#}")), cx),
        }
        cx.emit(HookPaneEvent::Edited);
    }

    /// The switch of an inherited hook.
    fn set_runs(&mut self, place: &HookPlace, runs: bool, cx: &mut Context<Self>) {
        let mut now = self.now(cx);
        now.set_skipped(place, !runs);
        self.skip = now.skip;
        self.edited(cx);
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.recount(cx);
        cx.emit(HookPaneEvent::Edited);
    }
}

/// The tab of a folder or collection: how many hooks run, or that they need a look or are not saved.
pub(super) fn hooks_label(pane: &Entity<HookPane>, cx: &App) -> String {
    let hooks = pane.read(cx);
    match hooks.count() {
        _ if hooks.needs_a_look() => "Hooks !".into(),
        _ if hooks.is_unsaved(cx) => "Hooks •".into(),
        0 => "Hooks".into(),
        count => format!("Hooks {count}"),
    }
}

impl Render for HookPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .track_focus(&self.focus)
            .w_full()
            .gap(space::LG)
            .children(self.render_notes(cx))
            .children(self.render_waiting(cx))
            .child(self.render_editor(cx))
            .children(self.render_imported(cx))
            .child(self.render_run_order(cx).pt(space::LG))
    }
}
