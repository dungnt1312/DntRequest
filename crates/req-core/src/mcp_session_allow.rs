//! "Allow for this session": groups of MCP tools the user lets through without a question in one project, until the app
//! closes. In memory only. It stands in for "Ask" and for nothing else: a group set to Deny stays denied, and what is
//! asked about even under "Allow" is asked about here too. Only the user's own buttons call `allow_for_session`.

use crate::mcp_tool_permissions::ToolGroup;
use crate::project_ref::ProjectKey;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Shared by the app and its MCP server.
#[derive(Clone, Default)]
pub struct SessionAllows(Arc<Mutex<Vec<(ProjectKey, ToolGroup)>>>);

impl SessionAllows {
    fn list(&self) -> MutexGuard<'_, Vec<(ProjectKey, ToolGroup)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The groups that can be allowed this way.
    pub fn is_possible(group: ToolGroup) -> bool {
        matches!(group, ToolGroup::Write | ToolGroup::Delete)
    }

    /// The user pressed the button of a question about `group`.
    pub fn allow_for_session(&self, project: ProjectKey, group: ToolGroup) {
        let mut list = self.list();
        if Self::is_possible(group) && !list.contains(&(project.clone(), group)) {
            list.push((project, group));
        }
    }

    pub(crate) fn covers(&self, project: &ProjectKey, group: ToolGroup) -> bool {
        self.list().iter().any(|(of, allowed)| of == project && *allowed == group)
    }

    pub fn revoke(&self, project: &ProjectKey, group: ToolGroup) {
        self.list().retain(|(of, allowed)| of != project || *allowed != group);
    }

    /// In every project: the user has set the group to something else.
    pub fn revoke_group(&self, group: ToolGroup) {
        self.list().retain(|(_, allowed)| *allowed != group);
    }

    /// In the order they were given.
    pub fn all(&self) -> Vec<(ProjectKey, ToolGroup)> {
        self.list().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::SessionAllows;
    use crate::mcp_tool_permissions::ToolGroup;
    use crate::project_ref::ProjectKey;
    use std::path::Path;

    #[test]
    fn one_group_of_one_project_until_revoked() {
        let [shop, billing] = ["C:/work/shop", "C:/work/billing"].map(|dir| ProjectKey::of_dir(Path::new(dir)));
        let allows = SessionAllows::default();
        for group in ToolGroup::ALL {
            allows.allow_for_session(shop.clone(), group);
            allows.allow_for_session(shop.clone(), group);
        }
        assert_eq!(allows.all(), [(shop.clone(), ToolGroup::Write), (shop.clone(), ToolGroup::Delete)], "only what is asked by default");
        assert!(allows.covers(&shop, ToolGroup::Write) && !allows.covers(&billing, ToolGroup::Write));
        allows.revoke(&shop, ToolGroup::Write);
        assert_eq!(allows.all(), [(shop.clone(), ToolGroup::Delete)]);
        allows.allow_for_session(billing, ToolGroup::Delete);
        allows.revoke_group(ToolGroup::Delete);
        assert!(allows.all().is_empty() && SessionAllows::default().all().is_empty());
    }
}
