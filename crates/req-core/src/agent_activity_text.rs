//! What the agent activity log says about the arguments of a tool call: names of items, and which kinds of
//! fields were written. A value never gets here: texts are taken from the few arguments that are
//! names, everything else is only counted. The caller masks what comes out.

use serde_json::Value;

fn name<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args[key].as_str().map(str::trim).filter(|text| !text.is_empty())
}

/// What the call was about, to be read, and as a path to open.
pub(crate) fn target_of(tool: &str, args: &Value, result: Option<&Value>) -> (Option<String>, Option<String>) {
    let own = |text: &str| (Some(text.to_string()), Some(text.to_string()));
    let in_result = |key: &str| result.and_then(|result| name(result, key));
    match tool {
        "rename_item" | "move_item" => {
            let Some(from) = name(args, "from") else { return (None, None) };
            let to = in_result(if tool == "rename_item" { "to" } else { "path" }).or(name(args, "to"));
            match to {
                Some(to) if to != from => (Some(format!("{from} → {to}")), Some(to.to_string())),
                _ => own(from),
            }
        }
        "save_environment" => {
            let (collection, environment) = (name(args, "collection").unwrap_or("?"), name(args, "name").unwrap_or("?"));
            let to = name(args, "rename_to").map_or_else(String::new, |to| format!(" → {to}"));
            (Some(format!("{collection} · environment {environment}{to}")), name(args, "collection").map(String::from))
        }
        "delete_entry" => {
            let place = name(args, "path").or(name(args, "collection"));
            let what = [name(args, "kind"), name(args, "name")].into_iter().flatten().collect::<Vec<_>>().join(" ");
            (Some(format!("{} · {what}", place.unwrap_or("?"))), place.map(String::from))
        }
        "restore_item" => in_result("path").map_or((None, None), own),
        "order_items" => name(args, "parent").map_or((Some("the collections".into()), None), own),
        "import_collection" => in_result("collection").map_or((None, None), own),
        "save_requests" => {
            let first = args["requests"].as_array().and_then(|items| name(items.first()?, "path"));
            (count(&args["requests"], "request", "requests").map(|requests| first.map_or(requests.clone(), |first| format!("{requests}, first {first}"))), None)
        }
        "send_request" if name(args, "path").is_none() => {
            let place = name(args, "collection").map_or_else(String::new, |collection| format!(" in {collection}"));
            (Some(format!("unsaved request{place}")), name(args, "collection").map(String::from))
        }
        _ => {
            let place = name(args, "path").map(String::from).or_else(|| {
                let collection = name(args, "collection")?;
                Some(name(args, "name").map_or_else(|| collection.to_string(), |panel| format!("{collection} · panel {panel}")))
            });
            let shown = match (place, name(args, "environment")) {
                (Some(place), Some(environment)) => Some(format!("{place} · environment {environment}")),
                (place, _) => place,
            };
            // A report has a made-up name, not one of an item.
            let shown = shown.or_else(|| (tool == "read_run_report").then(|| name(args, "id").map(String::from)).flatten());
            (shown, name(args, "path").or(name(args, "collection")).map(String::from))
        }
    }
}

fn count(rows: &Value, one: &str, many: &str) -> Option<String> {
    match rows.as_array()?.len() {
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    }
}

/// The fields of `written` in the words given here; `None` in the list = a field that is only named.
fn fields(written: &Value, known: &[(&str, &str, Option<&str>)]) -> Option<String> {
    let said: Vec<String> = known
        .iter()
        .filter(|(key, ..)| written.get(key).is_some())
        .map(|(key, one, many)| many.and_then(|many| count(&written[key], one, many)).unwrap_or_else(|| one.to_string()))
        .collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// What a write changed, for example "url, 2 headers, body".
pub(crate) fn summary_of(tool: &str, args: &Value, result: Option<&Value>) -> Option<String> {
    const REQUEST: [(&str, &str, Option<&str>); 11] = [
        ("method", "method", None),
        ("url", "url", None),
        ("params", "param", Some("params")),
        ("headers", "header", Some("headers")),
        ("body", "body", None),
        ("auth", "auth", None),
        ("settings", "settings", None),
        ("captures", "capture", Some("captures")),
        ("assertions", "assertion", Some("assertions")),
        ("run", "run options", None),
        ("docs", "description", None),
    ];
    const FOLDER: [(&str, &str, Option<&str>); 5] = [("color", "color", None), ("base_url", "base url", None), ("auth", "auth", None), ("headers", "header", Some("headers")), ("variables", "variable", Some("variables"))];
    match tool {
        "save_request" => fields(&args["request"], &REQUEST),
        "save_folder_settings" => fields(&args["settings"], &FOLDER),
        "import_curl" => Some("request from a cURL command".into()),
        "save_environment" => Some(name(args, "copy_from").map_or_else(|| if name(args, "rename_to").is_some() { "another name" } else if args["default"] == true { "the default one" } else { "new" }.to_string(), |from| format!("copy of {from}"))),
        "set_environment_variable" => name(args, "key").map(|key| format!("variable {key}")),
        "order_items" => count(&args["names"], "item put first", "items put first"),
        "set_variables" => count(&args["variables"], "variable", "variables"),
        "save_dashboard_panel" => {
            let kind = if args["response_value"].is_object() { "value from responses" } else { "own requests" };
            let every = args["refresh_minutes"].as_u64().map_or_else(String::new, |minutes| format!(", every {minutes} min"));
            Some(format!("{kind}{every}, {}", name(args, "request").unwrap_or("no request")))
        }
        "clear_cookies" => result.and_then(|result| result["removed"].as_u64()).map(|removed| format!("{removed} cookies removed")),
        "save_scheduled_check" => args["every_minutes"].as_u64().map(|minutes| format!("every {minutes} min")),
        "delete_entry" => result.filter(|result| result["deleted"] == true).map(|_| "deleted".into()),
        "delete_item" => result.filter(|result| result["deleted"] == true).map(|_| "moved to the trash".into()),
        "run_collection" => {
            let count = |key: &str| result?["summary"][key].as_u64();
            let (passed, failed) = (count("passed")?, count("failed")? + count("errors")?);
            let skipped = count("skipped").filter(|n| *n > 0).map_or_else(String::new, |n| format!(", {n} skipped"));
            Some(format!("{passed} passed, {failed} failed{skipped}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{summary_of, target_of};
    use serde_json::json;

    #[test]
    fn only_names_and_counts_are_said() {
        let request = json!({"url": "https://a.test/?key=v1", "headers": [{"key": "X", "value": "v2"}], "params": [], "body": {"content": "v3"}, "v4": "v5"});
        let args = json!({"path": "shop/a", "request": request, "note": "v6"});
        assert_eq!(summary_of("save_request", &args, None).as_deref(), Some("url, 0 params, 1 header, body"));
        assert_eq!(target_of("save_request", &args, None).0.as_deref(), Some("shop/a"));
        let inline = json!({"request": {"url": "https://a.test/v7"}, "collection": "shop"});
        assert_eq!(target_of("send_request", &inline, None), (Some("unsaved request in shop".into()), Some("shop".into())));
        assert_eq!(summary_of("set_environment_variable", &json!({"key": "token", "value": "v8"}), None).as_deref(), Some("variable token"));
        assert_eq!(summary_of("set_variables", &json!({"variables": [{"key": "token", "value": "v8"}, {"key": "a"}]}), None).as_deref(), Some("2 variables"));
        assert_eq!((summary_of("import_curl", &json!({"curl": "curl v9"}), None).as_deref(), summary_of("read_request", &args, None)), (Some("request from a cURL command"), None));
    }

    #[test]
    fn a_moved_item_is_opened_where_it_is_now() {
        let moved = json!({"from": "shop/a", "path": "shop/deep/a"});
        assert_eq!(target_of("move_item", &json!({"from": "shop/a", "to_parent": "shop/deep"}), Some(&moved)), (Some("shop/a → shop/deep/a".into()), Some("shop/deep/a".into())));
        assert_eq!(target_of("move_item", &json!({"from": "shop/a"}), None).0.as_deref(), Some("shop/a"));
        let panel = json!({"collection": "shop", "name": "orders", "environment": "dev", "request": "shop/stats"});
        assert_eq!(target_of("save_dashboard_panel", &panel, None), (Some("shop · panel orders · environment dev".into()), Some("shop".into())));
    }
}
