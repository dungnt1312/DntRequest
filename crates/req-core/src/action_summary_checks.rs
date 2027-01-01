//! A change of the scheduled checks of a collection, in the words of a question.

use crate::action_summary::{SummaryPlace, SummaryWriter, counted};
use crate::action_summary_changes::{IN_TRASH, STARTS_BY_SETTING, starts_by_setting};
use crate::agent_approval_defaults::ApprovalPlace;
use crate::item_path::ItemPath;
use crate::name_match::same_name;
use crate::schedule_job::JobId;
use crate::scheduled_check_store::{ScheduledCheck, checks_of_text};

fn sends(place: SummaryPlace, check: &ScheduledCheck) -> String {
    let with = check.environment.as_ref().map_or_else(|| "without an environment".to_string(), |name| format!("with environment {name}"));
    let every = check.every_minutes;
    if !check.folder {
        return format!("sends {} every {every} min {with}, expects status {}", check.request, check.expect_status);
    }
    // One that is only proposed may name a folder that is not there yet.
    let count = ItemPath::parse(&check.request).ok().and_then(|path| place.ws.request_paths_in(&path).ok()).map_or_else(String::new, |paths| format!(" ({})", counted(paths.len(), "request")));
    format!("runs folder {}{count} every {every} min {with}", check.request)
}

pub(crate) fn describe_checks(w: &mut SummaryWriter, place: SummaryPlace, before: &str, after: &str) {
    let (before, after) = (checks_of_text(before), checks_of_text(after));
    let of = |checks: &[ScheduledCheck], request: &str| checks.iter().find(|check| same_name(&check.request, request)).cloned();
    for check in after.iter().filter(|check| !before.contains(check)) {
        let old = of(&before, &check.request);
        w.say(if old.is_some() { "Check" } else { "New check" }, &check.request);
        w.warn("Schedule", sends(place, check));
        if let Some(old) = old {
            w.say("Until now", sends(place, &old));
        }
        let collection = check.request.split('/').next().unwrap_or_default();
        let by_setting = ApprovalPlace::job(&JobId::Check(check.request.clone())).is_ok_and(|at| starts_by_setting(place, collection, &at));
        w.say("Starts", if by_setting { STARTS_BY_SETTING } else { "after you approve it in the Monitor" });
    }
    for check in before.iter().filter(|check| of(&after, &check.request).is_none()) {
        w.say("Deletes", format!("the scheduled check of {}", check.request));
        w.say("Until now", sends(place, check));
        w.say("Undo", IN_TRASH);
    }
}
