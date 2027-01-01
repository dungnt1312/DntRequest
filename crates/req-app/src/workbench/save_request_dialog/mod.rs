//! "Save request" / "Save request as": the name, and the collection or folder it goes to. The dialog only chooses;
//! `save_to_place` writes. Opened by the user alone: no tool reaches it.

mod dialog_view;
mod folder_choice;
mod new_folder_row;
mod save_to_place;

use super::tree_panel::NavKey;
use folder_choice::FolderChoice;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use req_core::folder_colors::FolderColors;
use req_core::item_path::ItemPath;
use req_core::save_destination::{folders_only, free_name, place_for};
use req_core::workspace_store::Workspace;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveKind {
    /// The request has no file yet.
    New,
    /// "Save as" of a saved request.
    Copy,
}

pub(super) enum SaveDialogEvent {
    /// To this path, which was free a moment ago.
    Save(ItemPath),
    Cancel,
}

/// The dialog as the workbench holds it.
pub(crate) struct OpenSaveDialog {
    pub(super) dialog: Entity<SaveRequestDialog>,
    /// Who had the keyboard before.
    back: Option<FocusHandle>,
    _sub: Subscription,
}

pub(super) struct SaveRequestDialog {
    workspace: Workspace,
    kind: SaveKind,
    name: Entity<InputState>,
    /// The name to start from, and what was last put into the field: until the user types, a copy gets a name that
    /// is free in the chosen folder.
    base_name: String,
    offered_name: String,
    /// Folders to open on, best first.
    wanted: [Option<ItemPath>; 2],
    choice: FolderChoice,
    /// As in the sidebar.
    colors: FolderColors,
    filter: Entity<InputState>,
    new_folder: Option<new_folder_row::NewFolder>,
    /// Why nothing was saved, about the name.
    error: Option<SharedString>,
    /// Why the folders could not be read.
    tree_error: Option<SharedString>,
    /// The keyboard is on the list of folders.
    focus: FocusHandle,
    scroll: ScrollHandle,
    _subs: [Subscription; 2],
}

impl EventEmitter<SaveDialogEvent> for SaveRequestDialog {}

impl SaveRequestDialog {
    fn new(workspace: Workspace, kind: SaveKind, base_name: String, wanted: [Option<ItemPath>; 2], colors: FolderColors, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let offered_name = base_name.clone();
        let name = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Request name");
            state.set_value(offered_name.clone(), window, cx);
            state
        });
        name.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter folders"));
        let subs = [
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe_in(&filter, window, |this, filter, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let typed = filter.read(cx).value().to_string();
                    this.choice.filter_changed(&typed);
                    this.choice_changed(window, cx);
                }
                // Into the list, where Enter saves: the match was chosen by the filter, not by the user.
                InputEvent::PressEnter { .. } => window.focus(&this.focus, cx),
                _ => {}
            }),
        ];
        let mut this = Self {
            workspace,
            kind,
            name,
            base_name,
            offered_name,
            wanted,
            choice: FolderChoice::default(),
            colors,
            filter,
            new_folder: None,
            error: None,
            tree_error: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _subs: subs,
        };
        this.reload(window, cx);
        this
    }

    /// Reads the folders off the UI thread.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.clone();
        let task = cx.background_spawn(async move { ws.tree().map(folders_only) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(folders) => {
                        this.tree_error = None;
                        this.choice.load(folders, this.wanted.clone());
                    }
                    Err(err) => this.tree_error = Some(format!("{err:#}").into()),
                }
                this.choice_changed(window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn filter_text(&self, cx: &App) -> String {
        self.filter.read(cx).value().to_string()
    }

    fn scroll_to_choice(&self, cx: &App) {
        let rows = self.choice.rows(&self.filter_text(cx));
        if let Some(index) = self.choice.position(&rows) {
            self.scroll.scroll_to_item(index);
        }
    }

    /// After anything that may have chosen another folder.
    fn choice_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.scroll_to_choice(cx);
        if self.kind == SaveKind::Copy
            && self.name.read(cx).value() == self.offered_name.as_str()
            && let Some(free) = self.choice.selected.as_ref().and_then(|folder| free_name(&self.workspace, Some(folder), &self.base_name).ok())
            && free.name() != self.offered_name
        {
            self.offered_name = free.name().to_string();
            let (name, typing) = (self.offered_name.clone(), self.name.focus_handle(cx).is_focused(window));
            self.name.update(cx, |state, cx| {
                state.set_value(name, window, cx);
                if typing {
                    state.select_all(window, cx);
                }
            });
        }
        cx.notify();
    }

    fn choose(&mut self, path: &ItemPath, window: &mut Window, cx: &mut Context<Self>) {
        self.choice.selected = Some(path.clone());
        self.new_folder = None;
        window.focus(&self.focus, cx);
        self.choice_changed(window, cx);
    }

    fn press(&mut self, key: NavKey, window: &mut Window, cx: &mut Context<Self>) {
        let filter = self.filter_text(cx);
        self.choice.press(key, &filter);
        self.choice_changed(window, cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A folder name still being typed is part of what the user sees as the destination.
        if !self.commit_new_folder(window, cx) {
            return;
        }
        let Some(folder) = &self.choice.selected else {
            return self.show_error("Create a collection first: a request is saved in one.".into(), cx);
        };
        match place_for(&self.workspace, folder, &self.name.read(cx).value()) {
            Ok(path) => cx.emit(SaveDialogEvent::Save(path)),
            Err(err) => self.show_error(format!("{err:#}").into(), cx),
        }
    }

    fn show_error(&mut self, error: SharedString, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    /// Esc: the innermost thing first.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_folder.is_some() {
            self.cancel_new_folder(window, cx);
        } else if !self.filter_text(cx).is_empty() {
            self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
            self.choice.filter_changed("");
            window.focus(&self.focus, cx);
            self.choice_changed(window, cx);
        } else {
            cx.emit(SaveDialogEvent::Cancel);
        }
    }
}
