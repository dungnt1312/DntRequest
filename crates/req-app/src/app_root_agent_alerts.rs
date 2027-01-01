//! What agents did that the user must hear about, once for the whole app and whichever project it was in: a call that
//! held the value of a secret (after a few of them the agent's tools are locked in that project, and the toast unlocks
//! exactly that one), and a yes that no longer counted.

use crate::app_root::AppRoot;
use crate::open_projects::label_if_several;
use crate::send_question_rows::caller_label;
use crate::ui::ui_toast::{self, Toast};
use gpui_kit::*;
use req_core::caller_policy::Caller;
use req_core::environment_moves::{EnvironmentMove, take_environment_moves};
use req_core::mcp_action_question::take_not_done;
use req_core::project_ref::ProjectKey;
use req_core::secret_guess_guard::{GuessAlert, HitKind, MAX_HITS, take_alerts, unlock_agents};
use std::path::Path;
use std::time::Duration;

const LOOK_EVERY: Duration = Duration::from_millis(500);

/// A burst says the same thing many times: the newest refusal of each project is enough, and a lock before anything else.
/// Of the calls that were let through each short secret is named: they count, so there are only a few.
fn worth_showing(alerts: Vec<GuessAlert>) -> Vec<GuessAlert> {
    let mut shown: Vec<GuessAlert> = Vec::new();
    for alert in alerts {
        if !alert.locked && shown.iter().any(|other| other.root == alert.root && other.locked) {
            continue;
        }
        let same = |other: &GuessAlert| other.kind == alert.kind && (alert.kind != HitKind::StoredShort || (&other.name, &other.collection) == (&alert.name, &alert.collection));
        shown.retain(|other| other.root != alert.root || !(alert.locked || same(other)));
        shown.push(alert);
    }
    shown
}

/// `unlocked` is empty when another message had unlocked them before; `asked` is whom this one was about.
fn unlocked_text(unlocked: &[Caller], asked: Caller, place: &str) -> String {
    let who = if unlocked.is_empty() { &[asked] } else { unlocked };
    let who = who.iter().map(|caller| caller_label(*caller)).collect::<Vec<_>>().join(" and ");
    format!("Tools unlocked for {who}{place}. They lock again after {MAX_HITS} more calls with a secret's value.")
}

/// `place`: the project, when several are open. Never shown to an agent, who must not learn which secret it was.
fn alert_text(alert: &GuessAlert, place: &str) -> String {
    let (who, collection) = (caller_label(alert.caller), alert.collection.as_ref().map(|name| format!(" of collection {name}")).unwrap_or_default());
    let secret = format!("secret {}{collection}{place}", alert.name);
    if alert.locked {
        return format!("{who} used the value of {secret} several times. Its tools that send, write or delete are locked until you unlock them here or in Settings > MCP server; one call is forgiven every 10 minutes, but none with a value under 8 characters.");
    }
    match alert.kind {
        HitKind::Refused => format!("{who} sent the value of {secret}, written out or put together, in a tool call. The call was refused."),
        HitKind::StoredShort => format!("{who} set a variable to a value that is already {secret}. A short value can be found by trying, so this counts as a guess: {MAX_HITS} lock its tools."),
        // Always the same text, which is shown once: an agent can cause any number of these.
        HitKind::StoredLong => format!("{who} set variables to values that are already secrets{place}. Monitor > Agent activity says which."),
    }
}

impl AppRoot {
    pub(crate) fn watch_agent_alerts(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_EVERY).await;
                let done = this.update(cx, |root, cx| {
                    show_agent_alerts(cx);
                    root.follow_environment_moves(cx);
                });
                if done.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

impl AppRoot {
    /// An agent, or an undo, gave an environment another name or deleted it: panels that show it go on with the new name,
    /// or without one, and the user is told when it was one in use.
    fn follow_environment_moves(&mut self, cx: &mut Context<Self>) {
        for moved in take_environment_moves() {
            let mut used = false;
            for panel in self.panels.iter() {
                used |= panel.workbench.update(cx, |workbench, cx| workbench.follow_environment_move(&moved, cx));
            }
            if used {
                let EnvironmentMove { collection, from, to, .. } = &moved;
                let now = to.as_ref().map_or_else(|| "was deleted. The panel that used it has no environment now".to_string(), |to| format!("is called {to} now"));
                ui_toast::show(Toast::info(format!("Environment {from} of {collection} {now}.")), cx);
            }
        }
    }
}

/// "Unlock" of the toast and of Settings > MCP server.
pub(crate) fn unlock_tools(root: &Path, asked: Caller, place: &str, cx: &mut App) {
    let unlocked = unlock_agents(root);
    ui_toast::show(Toast::success(unlocked_text(&unlocked, asked, place)), cx);
}

fn show_agent_alerts(cx: &mut App) {
    for alert in worth_showing(take_alerts()) {
        let caller = alert.caller;
        let place = label_if_several(&ProjectKey::of_dir(&alert.root), cx).map(|label| format!(" of project {label}")).unwrap_or_default();
        let text = alert_text(&alert, &place);
        let toast = if alert.locked {
            let root = alert.root.clone();
            Toast::error(text).action("Unlock", move |_, cx| {
                unlock_tools(&root, caller, &place, cx);
            })
        } else {
            Toast::error(text)
        };
        ui_toast::show(toast, cx);
    }
    // The user pressed "Allow", but what the question was about had changed by then.
    for action in take_not_done() {
        ui_toast::show(Toast::error(format!("Not done: {action}. This changed since you were asked, so your yes does not count for it. The agent can ask again.")), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{alert_text, unlocked_text, worth_showing};
    use req_core::caller_policy::Caller;
    use req_core::secret_guess_guard::{GuessAlert, HitKind};

    #[test]
    fn every_locked_project_has_its_own_message() {
        let alert = |root: &str, name: &str, locked| GuessAlert { root: root.into(), caller: Caller::Mcp, name: name.into(), collection: None, kind: HitKind::Refused, locked };
        let shown = worth_showing(vec![alert("a", "1", false), alert("a", "2", true), alert("b", "3", false), alert("a", "4", false), alert("b", "5", false)]);
        assert_eq!(shown.iter().map(|alert| (alert.root.to_str().unwrap(), alert.name.as_str())).collect::<Vec<_>>(), [("a", "2"), ("b", "5")]);
        // A refusal right after it does not hide which value was stored.
        let stored = |name: &str| GuessAlert { kind: HitKind::StoredShort, ..alert("a", name, false) };
        let shown = worth_showing(vec![stored("pin"), stored("own"), stored("own"), alert("a", "own", false)]);
        assert_eq!(shown, [stored("pin"), stored("own"), alert("a", "own", false)]);
    }

    #[test]
    fn an_alert_names_the_secret_and_its_collection() {
        let alert = |collection: Option<&str>, kind, locked| GuessAlert { root: "a".into(), caller: Caller::Mcp, name: "pin".into(), collection: collection.map(String::from), kind, locked };
        assert!(alert_text(&alert(Some("shop"), HitKind::Refused, false), "").starts_with("MCP agent sent the value of secret pin of collection shop, written out or put together,"));
        assert!(alert_text(&alert(None, HitKind::Refused, false), " of project ws").starts_with("MCP agent sent the value of secret pin of project ws, written out or put together,"));
        assert!(alert_text(&alert(Some("shop"), HitKind::StoredShort, false), "").starts_with("MCP agent set a variable to a value that is already secret pin of collection shop. "));
        // An agent can cause many of these, so they all have one text and take one place on the screen.
        let long = alert_text(&alert(Some("shop"), HitKind::StoredLong, false), "");
        assert_eq!(long, alert_text(&GuessAlert { name: "other".into(), ..alert(None, HitKind::StoredLong, false) }, ""));
        assert!(alert_text(&alert(Some("shop"), HitKind::StoredShort, true), "").contains("are locked until you unlock them"));
    }

    #[test]
    fn unlocking_says_whose_tools_and_where() {
        let text = unlocked_text(&[Caller::Mcp], Caller::Mcp, " of project shop");
        assert_eq!(text, "Tools unlocked for MCP agent of project shop. They lock again after 5 more calls with a secret's value.");
        // One press unlocks everybody in the project.
        assert!(unlocked_text(&[Caller::Chat, Caller::Mcp], Caller::Mcp, "").starts_with("Tools unlocked for AI chat and MCP agent. "));
        assert!(unlocked_text(&[], Caller::Chat, "").starts_with("Tools unlocked for AI chat. "));
    }
}
