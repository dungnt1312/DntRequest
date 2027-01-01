//! The requests of a run as rows, and how they survive a change of the saved requests.

use req_core::collection_runner::PlannedRequest;

/// One request of the plan as shown.
pub(super) struct PlanRow {
    pub path: String,
    pub method: String,
    pub skip: bool,
    /// "only if token has a value".
    pub condition: Option<String>,
    pub on: bool,
}

fn condition_text(planned: &PlannedRequest) -> Option<String> {
    let condition = planned.doc.run.only_if.as_ref()?;
    Some(match &condition.equals {
        Some(value) => format!("only if {} = {value}", condition.variable),
        None => format!("only if {} has a value", condition.variable),
    })
}

/// The rows for `plan`, keeping the order and the ticks the user gave to rows still there.
pub(super) fn merge_plan(old: &[PlanRow], plan: &[PlannedRequest]) -> Vec<PlanRow> {
    let place = |path: &str| old.iter().position(|row| row.path == path);
    let mut rows: Vec<PlanRow> = plan
        .iter()
        .map(|planned| {
            let path = planned.path.as_str().to_string();
            let skip = planned.doc.run.skip;
            // A changed "skip" counts more than an old tick.
            let on = place(&path).map(|i| &old[i]).filter(|row| row.skip == skip).map_or(!skip, |row| row.on);
            PlanRow { method: planned.doc.method.clone(), condition: condition_text(planned), path, skip, on }
        })
        .collect();
    // Stable: new requests stay in tree order after the known ones.
    rows.sort_by_key(|row| place(&row.path).unwrap_or(usize::MAX));
    rows
}

#[cfg(test)]
mod tests {
    use super::{PlanRow, merge_plan};
    use req_core::collection_runner::plan_run;
    use req_core::item_path::ItemPath;
    use req_core::request_model::{RequestDoc, RunRules};
    use req_core::workspace_store::Workspace;

    fn shown(rows: &[PlanRow]) -> Vec<(&str, bool)> {
        rows.iter().map(|row| (row.path.as_str(), row.on)).collect()
    }

    #[test]
    fn a_reloaded_plan_keeps_order_and_ticks_and_follows_a_new_skip() {
        let dir = std::env::temp_dir().join(format!("req-run-tab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ws = Workspace::open(&dir).unwrap();
        let save = |name: &str, skip: bool| {
            let doc = RequestDoc { url: "http://127.0.0.1/".into(), run: RunRules { skip, only_if: None }, ..Default::default() };
            ws.write_request(&ItemPath::parse(name).unwrap(), &doc).unwrap();
        };
        let plan = || plan_run(&ws, &ItemPath::parse("shop").unwrap()).unwrap();
        save("shop/a", false);
        save("shop/b", true);
        save("shop/c", false);
        let mut rows = merge_plan(&[], &plan());
        assert_eq!(shown(&rows), [("shop/a", true), ("shop/b", false), ("shop/c", true)]);

        rows.swap(0, 2);
        rows[0].on = false;
        save("shop/a", true);
        save("shop/aa", false);
        rows = merge_plan(&rows, &plan());
        assert_eq!(shown(&rows), [("shop/c", false), ("shop/b", false), ("shop/a", false), ("shop/aa", true)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
