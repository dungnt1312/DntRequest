//! What the user adds to a question with `@` or "Attach last response": requests, folders and
//! environments as the read tools answer them (an environment gives names and non-secret values
//! only), and a response in the gateway's masked form. Everything is masked again here.

use crate::api_tool_registry::{ToolContext, default_registry};
use crate::collection_environment_store::CollectionEnvironments;
use crate::http_request_sender::ResponseData;
use crate::secret_mask::SecretSet;
use crate::shown_text::one_line;
use crate::workspace_store::{TreeNode, Workspace};
use anyhow::Result;
use serde_json::json;

/// Cap of an attached response body.
const MAX_ATTACHED_BODY_BYTES: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mention {
    Request(String),
    Folder(String),
    Environment { collection: String, name: String },
}

impl Mention {
    pub fn label(&self) -> String {
        match self {
            Mention::Request(path) => path.clone(),
            Mention::Folder(path) => format!("{path}/"),
            Mention::Environment { collection, name } => format!("{collection} env: {name}"),
        }
    }
}

fn walk(nodes: &[TreeNode], out: &mut Vec<Mention>) {
    for node in nodes {
        match node {
            TreeNode::Folder { path, children } => {
                out.push(Mention::Folder(path.to_string()));
                walk(children, out);
            }
            // A WebSocket is the user's own; no tool can read or open one.
            TreeNode::Request { method, .. } if method == crate::websocket_request::WEBSOCKET_METHOD => {}
            TreeNode::Request { path, .. } => out.push(Mention::Request(path.to_string())),
        }
    }
}

/// Everything that can be mentioned: the tree, then the environments of every collection.
pub fn mention_candidates(ws: &Workspace) -> Vec<Mention> {
    let tree = ws.tree().unwrap_or_default();
    let mut out = Vec::new();
    walk(&tree, &mut out);
    for node in &tree {
        let TreeNode::Folder { path, .. } = node else { continue };
        let names = CollectionEnvironments::open(ws, path.as_str()).and_then(|store| store.list()).unwrap_or_default();
        out.extend(names.into_iter().map(|name| Mention::Environment { collection: path.to_string(), name }));
    }
    out
}

/// Candidates matching what was typed after `@`, names that start with it first.
pub fn filter_mentions<'a>(all: &'a [Mention], query: &str, limit: usize) -> Vec<&'a Mention> {
    let query = query.to_lowercase();
    let mut found: Vec<(usize, &Mention)> = all
        .iter()
        .filter_map(|m| {
            let label = m.label().to_lowercase();
            let name_starts = label.trim_end_matches('/').rsplit(['/', ' ']).next().is_some_and(|n| n.starts_with(&query));
            label.contains(&query).then_some((usize::from(!name_starts), m))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().take(limit).map(|(_, m)| m).collect()
}

/// The content of one mention: exactly what the matching read tool returns.
pub fn mention_content(ctx: &ToolContext, mention: &Mention, secrets: &SecretSet) -> Result<String> {
    let (tool, args) = match mention {
        Mention::Request(path) => ("read_request", json!({"path": path})),
        Mention::Folder(path) => ("list_items", json!({"path": path})),
        Mention::Environment { collection, name } => ("read_environment", json!({"collection": collection, "environment": name})),
    };
    Ok(secrets.mask(&default_registry().run(ctx, tool, &args)?.to_string()))
}

/// A response the way the gateway shows it to agents.
pub fn response_content(response: &ResponseData, secrets: &SecretSet) -> String {
    let masked = secrets.mask_response(response, MAX_ATTACHED_BODY_BYTES);
    serde_json::to_string(&masked).unwrap_or_default()
}

/// The message sent to the model: the question, then each attachment in its own block.
pub fn message_with_attachments(text: &str, attached: &[(String, String)]) -> String {
    let mut out = text.to_string();
    for (label, content) in attached {
        out.push_str(&format!("\n\n<attached name=\"{}\">\n{content}\n</attached>", one_line(label, 200).replace('"', "'")));
    }
    out
}
