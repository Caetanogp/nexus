//! From the rows the person picked to what to save: skills to create, the instructions' new text, and MCP servers to
//! add. A row Nexus already has is skipped, never overwritten.

use std::collections::BTreeSet;

use crate::{Found, Item, McpDraft, SkillDraft};

/// The most text the person's instructions hold, in bytes (Gateway's bound, `agent_instructions::MAX_BYTES`).
pub const MAX_INSTRUCTIONS: usize = 64 * 1024;

/// What Nexus has now, so an import adds to it and never replaces it.
#[derive(Debug, Clone, Default)]
pub struct Existing {
    /// The person's own skills' names.
    pub skills: Vec<String>,
    /// Settings' MCP servers' names.
    pub mcp_servers: Vec<String>,
    /// The person's instructions as saved.
    pub instructions: String,
    /// The account keeps no instructions (its Gateway has no such routes): instructions rows add nothing.
    pub no_instructions: bool,
}

impl Existing {
    /// Why this row would not change anything, for the list: None when it adds something.
    pub fn already(&self, row: &Found) -> Option<&'static str> {
        match &row.item {
            Item::Skill(draft) => self
                .skills
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&draft.name))
                .then_some("A skill with this name is already in Nexus"),
            Item::Mcp(draft) => self
                .mcp_servers
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&draft.name))
                .then_some("A server with this name is already in Nexus"),
            Item::Instructions(_) if self.no_instructions => Some("Your Nexus account does not keep instructions yet"),
            Item::Instructions(text) => self
                .instructions
                .contains(text.trim())
                .then_some("Already in your instructions"),
        }
    }
}

/// What to save.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub skills: Vec<SkillDraft>,
    /// The instructions' whole new text, when a picked file adds to them.
    pub instructions: Option<String>,
    pub mcp_servers: Vec<McpDraft>,
    /// Picked rows left out, with why.
    pub skipped: Vec<(String, String)>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.instructions.is_none() && self.mcp_servers.is_empty()
    }
}

/// The plan for the rows in `found` whose key is in `picked`.
pub fn plan(found: &[Found], picked: &BTreeSet<String>, existing: &Existing) -> Plan {
    let mut out = Plan::default();
    let mut skill_names: BTreeSet<String> = existing.skills.iter().map(|n| n.to_lowercase()).collect();
    let mut server_names: BTreeSet<String> = existing.mcp_servers.iter().map(|n| n.to_lowercase()).collect();
    let mut text = existing.instructions.clone();
    let mut added_text = false;
    for row in found.iter().filter(|row| picked.contains(&row.key)) {
        if let Some(why) = existing.already(row) {
            out.skipped.push((row.key.clone(), why.into()));
            continue;
        }
        match &row.item {
            Item::Skill(draft) => {
                // The same skill name from two tools: the first one picked wins.
                if !skill_names.insert(draft.name.to_lowercase()) {
                    out.skipped
                        .push((row.key.clone(), "Another picked skill has this name".into()));
                    continue;
                }
                out.skills.push(draft.clone());
            }
            Item::Mcp(draft) => {
                let mut draft = draft.clone();
                // The same server name from two tools: the later one takes its tool's tag (`github-cursor`).
                if server_names.contains(&draft.name.to_lowercase()) {
                    draft.name = format!("{}-{}", draft.name, row.source.tag());
                }
                if !server_names.insert(draft.name.to_lowercase()) {
                    out.skipped
                        .push((row.key.clone(), "Another picked server has this name".into()));
                    continue;
                }
                out.mcp_servers.push(draft);
            }
            Item::Instructions(body) => {
                if text.contains(body.trim()) {
                    continue;
                }
                text = with_block(&text, &heading(row), body);
                added_text = true;
            }
        }
    }
    if added_text {
        if text.len() > MAX_INSTRUCTIONS {
            out.skipped.push((
                "instructions".into(),
                "Your instructions would pass 64 KiB. Pick fewer files.".into(),
            ));
        } else {
            out.instructions = Some(text);
        }
    }
    out
}

fn heading(row: &Found) -> String {
    format!("## From {}: {}", row.source.label(), row.origin)
}

/// `text` with a new section at its end: the heading, a blank line, then the body.
fn with_block(text: &str, heading: &str, body: &str) -> String {
    let mut out = text.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(heading);
    out.push_str("\n\n");
    out.push_str(body.trim());
    out.push('\n');
    out
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
