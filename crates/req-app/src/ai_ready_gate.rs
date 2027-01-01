//! Why an "Ask AI" button of a panel is off, as app-wide state (GPUI globals) set by `ChatSidebar`: no provider is
//! configured, or the chat works in another project than the panel. Such a button looks locked and says why in its
//! tooltip. Its click still arrives: the chat opens nothing for it and repeats the reason.

use crate::ui::ui_context_menu::MenuItem;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use req_core::project_ref::ProjectKey;
use req_core::workspace_store::Workspace;

/// Tooltip of a locked "Ask AI" button.
pub const AI_LOCKED_TIP: &str = "Set up AI in Settings first";

struct AiReady(bool);

impl Global for AiReady {}

/// The project of a chat that has begun, and its name.
struct ChatProject(Option<(ProjectKey, String)>);

impl Global for ChatProject {}

/// Records the current state and redraws every window (buttons on other views read it).
pub fn set_ai_ready(ready: bool, cx: &mut App) {
    if cx.try_global::<AiReady>().is_some_and(|g| g.0 == ready) {
        return;
    }
    cx.set_global(AiReady(ready));
    cx.refresh_windows();
}

/// `None` = the next question may be about any panel.
pub fn set_chat_project(project: Option<(ProjectKey, String)>, cx: &mut App) {
    if cx.try_global::<ChatProject>().map_or(project.is_none(), |g| g.0 == project) {
        return;
    }
    cx.set_global(ChatProject(project));
    cx.refresh_windows();
}

/// Why a panel that shows `workspace` cannot ask now.
fn locked_reason(workspace: Option<&Workspace>, cx: &App) -> Option<SharedString> {
    if !cx.try_global::<AiReady>().is_some_and(|g| g.0) {
        return Some(AI_LOCKED_TIP.into());
    }
    let (project, name) = cx.try_global::<ChatProject>()?.0.as_ref()?;
    (workspace.map(ProjectKey::of).as_ref() != Some(project)).then(|| format!("The AI chat works in {name}. Start a new chat to ask about this project.").into())
}

/// The same for an "Ask AI" item of a menu.
pub fn gate_ask_item(item: MenuItem, workspace: Option<&Workspace>, cx: &App) -> MenuItem {
    item.locked(locked_reason(workspace, cx))
}

/// An "Ask AI" button with its tooltip `tip`, or dimmed with the reason. The click handler stays: `AppRoot` hands
/// it to the chat, which refuses.
pub fn gate_ask_button(button: Stateful<Div>, tip: &'static str, workspace: Option<&Workspace>, cx: &App) -> Stateful<Div> {
    let reason = locked_reason(workspace, cx);
    let button = if reason.is_some() { button.opacity(0.45) } else { button };
    let tip = reason.unwrap_or_else(|| tip.into());
    button.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}