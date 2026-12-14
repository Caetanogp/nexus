//! A plain project: one the person made with a name and no folder, kept in the sidebar's project groups
//! (`workspace/project_groups.rs`, which re-exports it at its old path).

use serde::{Deserialize, Serialize};

/// A project the person made with a name and no folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlainProject {
    pub id: String,
    pub name: String,
    pub created_ms: i64,
}
