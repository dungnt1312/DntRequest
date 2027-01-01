//! The JSON that carries a GraphQL query: `{"query", "operationName", "variables"}`.

use crate::variable_substitution::{VarMap, unresolved};
use anyhow::{Result, ensure};
use serde_json::{Map, Value};

/// The parts with their variables filled in. The variables go in as text, not parsed: with a
/// secret shown as `{{name}}` they need not be JSON.
pub(crate) fn graphql_json(query: &str, variables: &str, operation_name: &str) -> Result<String> {
    let mut out = format!("{{\"query\":{}", Value::from(query));
    if !operation_name.trim().is_empty() {
        out.push_str(&format!(",\"operationName\":{}", Value::from(operation_name.trim())));
    }
    if !variables.trim().is_empty() {
        if unresolved(variables, &VarMap::new()).is_empty() {
            // The parser's own message may quote a value, which could be a secret.
            ensure!(serde_json::from_str::<Map<String, Value>>(variables).is_ok(), "the GraphQL variables are not a JSON object");
        }
        out.push_str(&format!(",\"variables\":{}", variables.trim()));
    }
    out.push('}');
    Ok(out)
}
