//! The words and colours of the Agent activity tab.

use crate::design_tokens::tokens;
use crate::monitor_view::{NO_PROJECT, PROJECT_NOT_NAMED};
use gpui_kit::*;
use req_core::agent_activity_log::ActivityRow;
use req_core::approvals_let_through::BY_SETTING;
use req_core::caller_policy::mcp_agent_text;
use time::{OffsetDateTime, Time, UtcOffset};

/// Local midnight.
pub(crate) fn start_of_today() -> u64 {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    let midnight = OffsetDateTime::now_utc().to_offset(offset).replace_time(Time::MIDNIGHT);
    u64::try_from(midnight.unix_timestamp()).unwrap_or(0) * 1000
}

pub(super) fn who(row: &ActivityRow) -> String {
    match row.caller.as_str() {
        "mcp" => mcp_agent_text(row.client.as_deref()),
        BY_SETTING => "Default setting".to_string(),
        caller => super::super::monitor_format::caller_label(caller).to_string(),
    }
}

pub(super) fn outcome_label(outcome: &str) -> &str {
    match outcome {
        "done" => "Done",
        "proposed" => "Proposed",
        "refused" => "Refused",
        "failed" => "Failed",
        other => other,
    }
}

pub(super) fn outcome_color(outcome: &str, cx: &App) -> Hsla {
    let tk = tokens(cx);
    match outcome {
        "done" => tk.success,
        "proposed" => tk.accent_text,
        "refused" => tk.warning,
        _ => tk.danger,
    }
}

/// Why it was refused, or what the user answered; for the table and the drawer.
pub(super) fn outcome_note(row: &ActivityRow) -> Option<&'static str> {
    Some(match (row.reason.as_deref(), row.asked.as_deref()) {
        (Some("permission"), _) => "MCP permissions",
        (Some("policy"), _) => "environment policy",
        (Some("blocked_host"), _) => "host not allowed",
        (Some("secret_in_arguments"), _) => "held a secret",
        (Some("locked"), _) => "too many secret guesses",
        (Some("secrets_unreadable"), _) => "secrets unreadable",
        (Some("changed"), _) => "changed since you were asked",
        (Some("user_denied"), _) => "you said no",
        (Some("timed_out"), _) => "no answer in time",
        (Some("project"), _) => "project missing or not open",
        (Some("environment"), _) => "environment missing or unknown",
        (_, Some("allowed")) => "you allowed it",
        (_, Some(BY_SETTING)) => "allowed by default setting",
        (_, Some("denied")) => "you said no to a part",
        (_, Some("timed_out")) => "a question had no answer",
        _ => return None,
    })
}

/// Its reason says so already.
pub(super) fn refused_without_project(row: &ActivityRow) -> bool {
    row.reason.as_deref() == Some("project")
}

/// What stands for the project of a row that has none.
pub(super) fn without_project(row: &ActivityRow) -> &'static str {
    if refused_without_project(row) { PROJECT_NOT_NAMED } else { NO_PROJECT }
}

#[cfg(test)]
mod tests {
    use super::{outcome_note, start_of_today, who, without_project};
    use crate::monitor_view::{NO_PROJECT, PROJECT_NOT_NAMED};
    use req_core::agent_activity_log::ActivityRow;

    #[test]
    fn a_row_says_who_and_why() {
        let row = ActivityRow { caller: "mcp".into(), client: Some("Cursor".into()), reason: Some("timed_out".into()), asked: Some("timed_out".into()), ..Default::default() };
        assert_eq!((who(&row).as_str(), outcome_note(&row)), ("MCP agent (says: Cursor)", Some("no answer in time")));
        assert_eq!(who(&ActivityRow { caller: "chat".into(), ..Default::default() }), "AI chat");
        assert_eq!(outcome_note(&ActivityRow::default()), None);
        let unplaced = ActivityRow { reason: Some("project".into()), ..Default::default() };
        assert_eq!((outcome_note(&unplaced), without_project(&unplaced), without_project(&ActivityRow::default())), (Some("project missing or not open"), PROJECT_NOT_NAMED, NO_PROJECT));
    }

    #[test]
    fn today_began_less_than_a_day_ago() {
        let now = req_core::app_paths::now_ms();
        // Clocks change by an hour twice a year.
        assert!(start_of_today() <= now && now - start_of_today() <= 25 * 3_600_000);
    }
}
