//! Which argument of a tool call holds the value of a secret, for the refusal of the call. It is named by the fields of
//! the tool's own schema only, and not further than to the first list or to a field the agent made up: a call can hold
//! thousands of guesses in a list, and naming the item would say which of them is right.

use serde_json::Value;

/// A JSON pointer such as `/request/headers`; `None` = the tool has no such argument. `holds`: whether a secret is in a value.
pub(crate) fn argument_place(args: &Value, schema: &Value, holds: impl Fn(&Value) -> bool) -> Option<String> {
    let (mut place, mut value, mut schema) = (String::new(), args, schema);
    while let Value::Object(map) = value {
        let known = |key: &String| schema["properties"].get(key);
        // One the agent made up holds it as well, by its name or its value: nothing more is said.
        if map.iter().any(|(key, value)| known(key).is_none() && (holds(&Value::from(key.as_str())) || holds(value))) {
            break;
        }
        let Some((key, inner)) = map.iter().find(|(_, value)| holds(value)) else { break };
        schema = known(key)?;
        place = format!("{place}/{key}");
        value = inner;
    }
    (!place.is_empty()).then_some(place)
}

#[cfg(test)]
mod tests {
    use super::argument_place;
    use crate::api_tool_registry::default_registry;
    use serde_json::{Value, json};

    fn place(tool: &str, args: Value) -> Option<String> {
        argument_place(&args, &default_registry().get(tool).unwrap().parameters(), |value| value.to_string().contains("4821"))
    }

    #[test]
    fn only_fields_of_the_tool_are_named() {
        assert_eq!(place("save_request", json!({"path": "shop/a", "request": {"url": "x", "body": {"type": "raw", "text": "4820 4821"}}})).as_deref(), Some("/request/body/text"));
        assert_eq!(place("create_folder", json!({"path": "shop/4821"})).as_deref(), Some("/path"));
        // Neither the item of a list nor a name the agent chose says which of its guesses it was.
        assert_eq!(place("save_request", json!({"path": "shop/a", "request": {"headers": [{"key": "a", "value": "4820"}, {"key": "b", "value": "4821"}]}})).as_deref(), Some("/request/headers"));
        assert_eq!(place("save_request", json!({"path": "shop/a", "request": {"guess-1": "4820", "guess-2": "4821"}})).as_deref(), Some("/request"));
        assert_eq!(place("save_request", json!({"path": "shop/a", "request": {"4821": "x"}})).as_deref(), Some("/request"));
        assert_eq!(place("save_request", json!({"guess-2": "4821"})), None);
        assert_eq!(place("save_request", json!({"path": "shop/a"})), None);
    }
}
