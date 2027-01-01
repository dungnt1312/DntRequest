//! The number of one panel (editor group) of the window. It stays with the panel for its whole life, over
//! restarts too, and is never given to another one: saved drafts name the panel they belong to.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EditorPanelId(pub u32);