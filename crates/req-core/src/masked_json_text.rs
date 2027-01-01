//! Reads a JSON text again after its secrets were replaced by `{{name}}`. A secret that was a number leaves
//! `{"pin": {{pin}}}`, which is no JSON any more: outside of a string such a name is read as the text `"{{pin}}"`.

use anyhow::{Result, anyhow};
use serde_json::Value;

fn with_quoted_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_string, mut escaped, mut rest) = (false, false, text);
    while let Some(c) = rest.chars().next() {
        if !in_string && let Some(end) = rest.strip_prefix("{{").and_then(|inner| inner.find("}}")) {
            let name = &rest[..end + 4];
            out.push_str(&Value::from(name).to_string());
            rest = &rest[name.len()..];
            continue;
        }
        (in_string, escaped) = match c {
            '"' if !escaped => (!in_string, false),
            '\\' if in_string => (true, !escaped),
            _ => (in_string, false),
        };
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

pub(crate) fn parse_masked_json(text: &str) -> Result<Value> {
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).or_else(|error| serde_json::from_str(&with_quoted_names(text)).map_err(|_| anyhow!("the body is not JSON: {error}")))
}

#[cfg(test)]
mod tests {
    use super::parse_masked_json;
    use serde_json::json;

    #[test]
    fn a_hidden_number_does_not_make_the_rest_unreadable() {
        let text = r#"{"pin":{{pin}},"list":[{{a b}},2],"text":"say \"{{pin}}\" {{x","deep":{"a":{"b":{}}}}"#;
        assert_eq!(parse_masked_json(text).unwrap(), json!({"pin": "{{pin}}", "list": ["{{a b}}", 2], "text": "say \"{{pin}}\" {{x", "deep": {"a": {"b": {}}}}));
        assert!(parse_masked_json("<html>{{pin}}</html>").unwrap_err().to_string().starts_with("the body is not JSON"));
        assert!(parse_masked_json("{\"pin\":12{{pin}}}").is_err());
    }
}
