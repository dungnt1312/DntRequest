//! JSON Schema of the request an AI writes (shared by `save_request` and `send_request`).

use crate::api_tool_hooks::hooks_schema;
use serde_json::{Value, json};

const DESCRIPTION: &str = "A note for people, never sent. Left out, the row with the same key keeps the one it has; an empty text removes it";

pub(crate) fn rows_schema(what: &str) -> Value {
    json!({
        "type": "array",
        "description": what,
        "items": {"type": "object", "properties": {
            "key": {"type": "string"},
            "value": {"type": "string"},
            "enabled": {"type": "boolean", "description": "false keeps the row but does not send it (default true)"},
            "description": {"type": "string", "description": DESCRIPTION}
        }, "required": ["key", "value"]}
    })
}

pub(crate) fn auth_schema() -> Value {
    json!({
        "type": "object",
        "description": "{\"type\":\"inherit\"} (from the parent folders, the default of a new saved request) | {\"type\":\"none\"} | {\"type\":\"bearer\",\"token\"} | {\"type\":\"basic\",\"username\",\"password\"} | {\"type\":\"api_key\",\"key\",\"value\",\"in_query\"} | {\"type\":\"oauth2\"} (the token the user obtained for the environment, sent as a bearer token; without one nothing is sent, and only the user can get or renew it, in the app)",
        "properties": {
            "type": {"type": "string", "enum": ["inherit", "none", "bearer", "basic", "api_key", "oauth2"]},
            "token": {"type": "string"},
            "username": {"type": "string"},
            "password": {"type": "string"},
            "key": {"type": "string"},
            "value": {"type": "string"},
            "in_query": {"type": "boolean", "description": "api_key: send as query parameter instead of header"}
        },
        "required": ["type"]
    })
}

fn body_schema() -> Value {
    json!({
        "type": "object",
        "description": "{\"type\":\"none\"} | {\"type\":\"raw\",\"content_type\":\"application/json\",\"text\":\"...\"} | {\"type\":\"form\",\"fields\":[{\"key\",\"value\"}]} | {\"type\":\"multipart\",\"parts\":[...]} | {\"type\":\"binary\",\"path\"} | {\"type\":\"graphql\",\"query\",\"variables\",\"operation_name\"} (method POST)",
        "properties": {
            "type": {"type": "string", "enum": ["none", "raw", "form", "multipart", "binary", "graphql"]},
            "content_type": {"type": "string", "description": "For raw; optional for binary"},
            "text": {"type": "string", "description": "For raw: the body as a string (JSON must be serialized)"},
            "fields": rows_schema("For form: urlencoded fields. Keys and values are plain, decoded text that is percent-encoded when sent: decode what you copy from an encoded body first (`%20` and `+` are a space), or it is encoded twice."),
            "parts": {
                "type": "array",
                "description": "For multipart/form-data",
                "items": {"type": "object", "properties": {
                    "key": {"type": "string"},
                    "type": {"type": "string", "enum": ["text", "file"]},
                    "value": {"type": "string", "description": "The text, or for a file its path relative to the workspace folder"},
                    "content_type": {"type": "string"},
                    "enabled": {"type": "boolean"},
                    "description": {"type": "string", "description": DESCRIPTION}
                }, "required": ["key", "type", "value"]}
            },
            "path": {"type": "string", "description": "For binary: file path relative to the workspace folder"},
            "query": {"type": "string", "description": "For graphql"},
            "variables": {"type": "string", "description": "For graphql: a JSON object, serialized"},
            "operation_name": {"type": "string", "description": "For graphql, optional"}
        },
        "required": ["type"]
    })
}

fn settings_schema() -> Value {
    json!({
        "type": "object",
        "description": "How it is sent; the object replaces the old settings, a field left out gets its default (`stream` stays as it is)",
        "properties": {
            "timeout_seconds": {"type": "integer", "minimum": 1},
            "follow_redirects": {"type": "boolean", "description": "Default true"},
            "max_redirects": {"type": "integer", "description": "Default 10"},
            "verify_tls": {"type": "boolean", "description": "Default true; only the user can turn it off, in the app"},
            "proxy": {
                "type": "object",
                "description": "{\"mode\":\"system\"} | {\"mode\":\"none\"} | {\"mode\":\"url\",\"url\":\"http://host:port\"}. Only the user can name a proxy, in the app; `url` is accepted only to keep the one already there.",
                "properties": {"mode": {"type": "string", "enum": ["system", "none", "url"]}, "url": {"type": "string"}},
                "required": ["mode"]
            },
            "http_version": {"type": "string", "enum": ["auto", "1.1", "2"]},
            "encode_url": {"type": "boolean", "description": "Default true: `params` are plain text and get percent-encoded; false sends them as typed, for values that are encoded already"},
            "cookies": {"type": "boolean", "description": "Default true: send and store the cookies of the collection's environment"},
            "stream": {"type": "boolean", "description": "Default false: show the user the answer line by line while it arrives; an event stream always is"}
        }
    })
}

fn captures_schema() -> Value {
    json!({
        "type": "array",
        "description": "Values to keep from the answer as variables, e.g. a login token. A captured value is a secret: it shows as {{name}} everywhere, also in the answer it came from. Only one you can read anyway, such as the host of the request, or one under 4 characters, such as a short id, is kept as a visible variable; a `note` says so. Use it as {{name}} in later requests.",
        "items": {"type": "object", "properties": {
            "from": {"type": "string", "enum": ["body", "header", "status", "cookie"]},
            "path": {"type": "string", "description": "body: JSONPath such as $.data.token (omit for the whole text); header / cookie: its name"},
            "regex": {"type": "string", "description": "Optional; group 1 of it is taken"},
            "into": {"type": "string", "description": "Variable name"},
            "scope": {"type": "string", "enum": ["environment", "run"], "description": "environment (default): stored as a secret of the environment in use; replacing an existing secret may ask the user. run: only for later requests of the same run_collection"},
            "enabled": {"type": "boolean"}
        }, "required": ["from", "into"]}
    })
}

fn assertions_schema() -> Value {
    json!({
        "type": "array",
        "description": "Checks on the answer; results come back as `tests`. A secret counts as {{name}}: compare it with equals {{name}} only.",
        "items": {"type": "object", "properties": {
            "subject": {"type": "string", "enum": ["status", "header", "body", "time", "size"], "description": "time in ms, size in bytes"},
            "path": {"type": "string", "description": "body: JSONPath (omit for the whole text); header: its name"},
            "operator": {"type": "string", "enum": ["equals", "not_equals", "contains", "matches", "less_than", "greater_than", "exists", "is_type"]},
            "expected": {"type": "string", "description": "Always text, e.g. \"200\"; may contain {{var}}; for is_type: string, number, integer, boolean, object, array, null"},
            "enabled": {"type": "boolean"}
        }, "required": ["subject", "operator"]}
    })
}

fn run_schema() -> Value {
    json!({
        "type": "object",
        "description": "How run_collection treats this request",
        "properties": {
            "skip": {"type": "boolean", "description": "Leave it out of runs"},
            "only_if": {"type": "object", "description": "Send only when the variable has a value, or this value", "properties": {"variable": {"type": "string"}, "equals": {"type": "string"}}, "required": ["variable"]}
        }
    })
}

pub(crate) fn request_schema() -> Value {
    json!({
        "type": "object",
        "description": "Request definition. All fields optional.",
        "properties": {
            "method": {"type": "string", "description": "HTTP method, default GET"},
            "url": {"type": "string", "description": "URL without query string (put the query in `params`, decoded); may contain {{var}}. Starting with `/` it is appended to the base URL of the folder or collection."},
            "path_variables": {
                "type": "array",
                "description": "Values of the `:name` segments in the path of `url` (`/users/:id`), one row for each. Plain, decoded text that is percent-encoded when sent, a `/` in it too; may contain {{var}}. A request with an empty one is not sent.",
                "items": {"type": "object", "properties": {"key": {"type": "string", "description": "The name without the colon"}, "value": {"type": "string"}, "description": {"type": "string", "description": DESCRIPTION}}, "required": ["key", "value"]}
            },
            "params": rows_schema("Query parameters. Keys and values are plain, decoded text that is percent-encoded when sent: decode what you copy from a URL first (`%20` and `+` are a space), or it is encoded twice. To send it exactly as written, set `encode_url` in `settings` to false."),
            "headers": rows_schema("HTTP headers"),
            "body": body_schema(),
            "auth": auth_schema(),
            "docs": {"type": "string", "description": "Markdown notes about the request"},
            "settings": settings_schema(),
            "captures": captures_schema(),
            "assertions": assertions_schema(),
            "run": run_schema(),
            "hooks": hooks_schema()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::request_schema;

    /// Agents copied `a%20b` from a URL into `params`, and it was encoded a second time.
    #[test]
    fn the_schema_says_that_query_values_are_plain_text() {
        let schema = request_schema();
        for field in ["url", "params"] {
            let text = schema["properties"][field]["description"].as_str().unwrap();
            assert!(text.contains("decoded"), "{field}: {text}");
        }
        assert!(schema["properties"]["params"]["description"].as_str().unwrap().contains("`%20`"));
    }

    /// The fields of a form are encoded when sent, like the query.
    #[test]
    fn the_schema_says_that_form_values_are_plain_text() {
        let text = request_schema()["properties"]["body"]["properties"]["fields"]["description"].as_str().unwrap().to_string();
        assert!(text.contains("decoded") && text.contains("`%20`"), "{text}");
    }
}
