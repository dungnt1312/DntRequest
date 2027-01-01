//! What the workbench tells `AppRoot`, and what `AppRoot` remembers for it between runs.

use super::{ProjectItemChange, SingleTab, TabDrag, TabMove, Workbench};
use gpui_kit::EventEmitter;
use req_core::editor_panel_layout::SplitAxis;
use std::collections::BTreeMap;

/// How a panel stands among the others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelPlace {
    Only,
    /// The sidebar, the header and the shortcuts are about it.
    Focused,
    Other,
}

/// What `AppRoot` remembers between runs for the workbench.
#[derive(Clone, Default)]
pub struct WorkbenchState {
    /// Selected environment per collection ("" = none).
    pub environments: BTreeMap<String, String>,
    pub open_tabs: Vec<String>,
    pub active_tab: Option<String>,
    pub collapsed_folders: Vec<String>,
    /// Share of the split taken by the request (`None` = default).
    pub request_share: Option<f32>,
    pub side_by_side: bool,
    pub last_save_folder: Option<String>,
}

pub(crate) enum WorkbenchEvent {
    /// Tabs / environment / folded folders / layout changed: save them in the UI prefs.
    StateChanged,
    /// "Ask AI": put this text in the chat input.
    AskAi(String),
    /// An AI button of the response: a prepared prompt with its context.
    QuickAction(crate::chat_sidebar::QuickAction),
    /// The project picker of the context bar was clicked here.
    ChooseProject(gpui_kit::Point<gpui_kit::Pixels>),
    /// "Reveal in tree": the tree must be on screen.
    ShowSidebar,
    /// Monitor, showing only the sends of this collection run.
    ShowRun(String),
    /// Monitor, with the send of this id open: the requests its hooks sent stand below it.
    ShowSend(String),
    /// Monitor, with a new value panel for this request and JSONPath.
    ChartValue { request: String, path: String },
    /// The owner chose to quit and drop the unsaved edits of this panel.
    QuitConfirmed,
    /// "Split right" or "Split down".
    Split(SplitAxis),
    /// The user closed the last tab: the panel goes too, unless it is the only one.
    LastTabClosed,
    /// "Close panel" of a panel without tabs.
    ClosePanel,
    /// Done here, for the other panels of the project.
    ProjectItems(ProjectItemChange),
    /// Shown here, unless another panel of the project has it already.
    OpenSingleTab(SingleTab),
    /// The same for the settings of this folder or collection, turned to a part of them.
    OpenSettings(req_core::item_path::ItemPath, Option<super::SettingsPart>),
    /// A right click on a request tab: `AppRoot` knows the other panels its menu offers.
    OpenTabMenu { tab: u64, position: gpui_kit::Point<gpui_kit::Pixels> },
    /// Chosen in that menu.
    MoveTab { tab: u64, to: TabMove },
    /// A tab of another panel was dropped on the strip here, at this place.
    TabDropped { drag: TabDrag, index: usize },
}

impl EventEmitter<WorkbenchEvent> for Workbench {}
