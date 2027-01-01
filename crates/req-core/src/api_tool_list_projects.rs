//! `list_projects`: the open projects by the names the `project` argument of the MCP server takes (`mcp_call_target`).

use crate::api_tool_registry::{FnTool, ToolContext, object_schema};
use crate::mcp_call_target::{labels_for_agents, project_labels};
use crate::project_ref::ProjectKey;
use anyhow::Result;
use serde_json::{Value, json};

pub(crate) const LIST_PROJECTS: &str = "list_projects";

fn list(ctx: &ToolContext, _: &Value) -> Result<Value> {
    let own = ProjectKey::of(ctx.real_workspace());
    let open = ctx.agent.projects();
    if open.is_empty() {
        // The chat works in one project and hears of no other.
        let labels = project_labels(&[ctx.real_workspace().root().to_path_buf()]);
        return Ok(json!({"projects": labels.iter().map(|label| json!({"project": label, "current": true})).collect::<Vec<_>>()}));
    }
    let rows = open.iter().zip(labels_for_agents(open)).map(|(project, label)| {
        let mut row = json!({"project": label, "current": !ctx.agent.names_no_project && ProjectKey::of(&project.workspace) == own});
        if label.is_none() {
            row["note"] = json!("its name is not shown, since its secrets could not be read");
        }
        row
    });
    Ok(json!({"projects": rows.collect::<Vec<_>>()}))
}

pub(crate) fn tool() -> FnTool {
    FnTool {
        name: LIST_PROJECTS,
        description: "The projects open in DntRequest, by the names that a `project` argument takes; `current` is the one this call is about. While several are open every other tool needs that argument; this one works without it, and then none is `current`.",
        parameters: || object_schema(json!({}), &[]),
        label: |_| "List open projects".into(),
        run: list,
    }
}
