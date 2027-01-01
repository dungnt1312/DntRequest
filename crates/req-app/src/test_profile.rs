//! A profile for tests that build real views: a workspace and a data folder of their own below the temp folder. The data
//! folder of this computer is out of reach from the first call on.

use crate::workbench::{Workbench, WorkbenchState};
use crate::{request_log_service, ui};
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use req_core::data_root::{DataRoot, RootKind};
use req_core::editor_panel_id::EditorPanelId;
use req_core::workspace_store::Workspace;
use std::path::PathBuf;
use std::sync::Once;

/// Of this run of the tests. Also the data folder of everything that asks for one.
fn root() -> PathBuf {
    static FIXED: Once = Once::new();
    let root = std::env::temp_dir().join(format!("req-app-views-{}", std::process::id()));
    FIXED.call_once(|| DataRoot { dir: root.join("data"), kind: RootKind::Custom }.fix().expect("the data folder of the tests"));
    root
}

/// An empty workspace. `name`: one per test.
pub(crate) fn workspace(name: &str) -> Workspace {
    let dir = root().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    Workspace::open(dir).unwrap()
}

/// A window with nothing in it, and what views ask the app for.
pub(crate) fn window(cx: &mut TestAppContext) -> &mut VisualTestContext {
    root();
    cx.update(|cx| {
        gpui_kit::init(cx);
        ui::ui_toast::init(cx);
        request_log_service::init_without_log(cx);
    });
    cx.add_empty_window()
}

/// The workbench of a panel that shows `workspace`.
pub(crate) fn workbench(workspace: &Workspace, cx: &mut VisualTestContext) -> Entity<Workbench> {
    let dir = workspace.root().to_path_buf();
    cx.update(|window, cx| cx.new(|cx| Workbench::new(EditorPanelId(1), None, dir, WorkbenchState::default(), window, cx)))
}
