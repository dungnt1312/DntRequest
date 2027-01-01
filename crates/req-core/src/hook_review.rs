//! Hooks that wait for the user, as the Approvals inbox, "Review all" and the banner of the editor show them. A yes counts
//! for exactly what was shown: it is refused when the script, or what it is compared with, is another one by now.
//! For the UI only; no tool calls anything here.

use crate::hook_approvals::{HookReason, WaitingHook, approve_hook, hook_text, waiting_hook};
use crate::hook_editor_state::approvals_of;
use crate::hook_write_approvals::names_written;
use crate::item_path::ItemPath;
use crate::request_hooks::{HookPlace, HookSlot, skip_text};
use crate::script_review_text::is_too_long;
use crate::shown_text::one_line;
use crate::workspace_store::Workspace;
use anyhow::{Result, ensure};

/// How the refusal of a send begins that a hook stopped.
pub const HOOK_WAITS: &str = "A hook is waiting for your review";
const MAX_NAME_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownHook {
    /// The request, folder or collection that has it.
    pub item: ItemPath,
    pub waiting: WaitingHook,
}

/// "Before request", "After response".
pub fn slot_title(slot: HookSlot) -> &'static str {
    match slot {
        HookSlot::Before => "Before request",
        HookSlot::After => "After response",
        HookSlot::Skip => "Skipped hooks",
    }
}

impl HookReason {
    /// For the user.
    pub fn text(self) -> &'static str {
        match self {
            Self::New => "It was not typed and saved by you in this app.",
            Self::Changed => "It was changed outside the editor since you approved it.",
            Self::Removed => "The hook you approved here is gone from the file, or its request or folder was deleted and made again. Requests will be sent without it.",
            Self::SkipChanged => "Which inherited hooks this request leaves out was changed outside the editor.",
        }
    }
}

impl ShownHook {
    /// "Before request · shop/auth/orders"
    pub fn title(&self) -> String {
        format!("{} · {}", slot_title(self.waiting.place.slot()), self.place())
    }

    pub fn place(&self) -> String {
        one_line(self.item.as_str(), MAX_NAME_CHARS)
    }

    pub fn is_request(&self) -> bool {
        self.waiting.place.is_request()
    }

    /// Variables the script writes. A yes to the script covers those it names in plain text.
    pub fn writes(&self) -> Vec<String> {
        if self.waiting.place.slot() == HookSlot::Skip { Vec::new() } else { names_written(&self.waiting.now) }
    }

    /// Nothing of this text can run, so no yes is taken.
    pub fn is_too_long(&self) -> bool {
        is_too_long(&self.waiting.now)
    }
}

/// The user read `shown` and said yes.
pub fn approve_shown_hook(ws: &Workspace, shown: &ShownHook) -> Result<()> {
    let (collection, place) = (shown.item.collection(), &shown.waiting.place);
    ensure!(!shown.is_too_long(), "{} is too long to run, so it cannot be approved.", shown.title());
    let now = waiting_hook(ws, collection, place, &hook_text(ws, collection, place)?)?;
    ensure!(now.as_ref() == Some(&shown.waiting), "{} is not what was shown here any more, so nothing was approved. Look at it again.", shown.title());
    // Compares the text once more, and the yes is stored for the text that was shown.
    approve_hook(ws, collection, place, &shown.waiting.now)
}

/// Those of the requests and folders of `collection`. A yes to a hook of an item that is gone waits for nothing.
pub(crate) fn waiting_hooks(ws: &Workspace, collection: &str) -> Result<Vec<ShownHook>> {
    let (top, approvals) = (ItemPath::parse(collection)?, approvals_of(ws, collection)?);
    let mut found = Vec::new();
    let mut look = |item: &ItemPath, place: HookPlace, text: &str| {
        found.extend(approvals.waiting(&place, text).map(|waiting| ShownHook { item: item.clone(), waiting }));
    };
    // A file that cannot be read is not sent either.
    for folder in ws.folder_paths(&top)? {
        let Ok(settings) = ws.read_folder_settings(&folder) else { continue };
        for slot in [HookSlot::Before, HookSlot::After] {
            look(&folder, HookPlace::folder(&folder, slot), settings.hooks.script(slot));
        }
    }
    for path in ws.request_paths_in(&top)? {
        let Ok(doc) = ws.read_request(&path) else { continue };
        for slot in [HookSlot::Before, HookSlot::After] {
            look(&path, HookPlace::request(&path, slot), doc.hooks.script(slot));
        }
        look(&path, HookPlace::request(&path, HookSlot::Skip), &skip_text(&doc.skip_inherited));
    }
    Ok(found)
}
