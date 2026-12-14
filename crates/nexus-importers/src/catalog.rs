//! A setup from the Nexus catalog, mapped to what Nexus keeps, as a scan's rows are. Gateway's install answer carries
//! the setup's manifest: `{ "skills": [{ name, description, content, … }], "mcpServers": [{ name, transport,
//! command?, args?, url?, env? }], "rules": [{ name, content }] }`.
//!
//! - Skills become the person's skills. A name they already have is left alone.
//! - MCP servers become Settings' servers, with the `env` names to fill in and no values (the catalog keeps none).
//! - Rules are added to the person's instructions under a heading that names the item.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::plan::{Existing, MAX_INSTRUCTIONS, Plan};
use crate::{mcp, skill};

/// What a row of the install view is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skill,
    Mcp,
    Rule,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Skill => "Skill",
            Kind::Mcp => "MCP server",
            Kind::Rule => "Instructions",
        }
    }
}

/// One thing in the setup, for the install view.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub name: String,
    /// A skill's description; a server's command or address.
    pub detail: String,
    /// Why it adds nothing (it is already in Nexus), or what the person does after the install.
    pub note: Option<String>,
    /// False when Nexus already has it.
    pub adds: bool,
}

/// The setup's rows and the plan that adds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contents {
    pub rows: Vec<Row>,
    pub plan: Plan,
}

/// The setup `manifest` from the item `from` (`maya/review-kit`), against what Nexus has.
pub fn setup(manifest: &Value, from: &str, existing: &Existing) -> Contents {
    let mut out = Contents::default();
    let mut skills: BTreeSet<String> = existing.skills.iter().map(|n| n.to_lowercase()).collect();
    let mut servers: BTreeSet<String> = existing.mcp_servers.iter().map(|n| n.to_lowercase()).collect();
    for entry in list(manifest, "skills") {
        let name = text(entry, "name");
        let Some((draft, _)) = skill::draft(&text(entry, "content"), &name, "catalog skill") else {
            continue;
        };
        let adds = skills.insert(draft.name.to_lowercase());
        out.rows.push(Row {
            kind: Kind::Skill,
            name: draft.name.clone(),
            detail: short(&draft.description),
            note: (!adds).then(|| "A skill with this name is already in Nexus".into()),
            adds,
        });
        if adds {
            out.plan.skills.push(draft);
        }
    }
    for entry in list(manifest, "mcpServers") {
        let Some(name) = mcp::server_name(&text(entry, "name")) else {
            continue;
        };
        let strings = |key: &str| -> Vec<String> {
            list(entry, key)
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        };
        let url = entry.get("url").and_then(Value::as_str).map(str::to_string);
        let command = entry.get("command").and_then(Value::as_str).map(str::to_string);
        let Some((draft, notes)) = mcp::finish(&name, command, strings("args"), url, strings("env"), Vec::new()) else {
            continue;
        };
        let adds = servers.insert(draft.name.to_lowercase());
        let detail = match (&draft.command, &draft.url) {
            (Some(command), _) => std::iter::once(command.as_str())
                .chain(draft.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" "),
            (None, Some(url)) => url.clone(),
            (None, None) => String::new(),
        };
        out.rows.push(Row {
            kind: Kind::Mcp,
            name: draft.name.clone(),
            detail,
            note: if adds {
                (!notes.is_empty()).then(|| notes.join(" "))
            } else {
                Some("A server with this name is already in Nexus".into())
            },
            adds,
        });
        if adds {
            out.plan.mcp_servers.push(draft);
        }
    }
    let mut instructions = existing.instructions.clone();
    let mut added = false;
    for entry in list(manifest, "rules") {
        let name = text(entry, "name");
        let body = text(entry, "content");
        if name.trim().is_empty() || body.trim().is_empty() {
            continue;
        }
        let adds = !instructions.contains(body.trim());
        if adds {
            instructions = with_block(&instructions, &format!("## From {from}: {}", name.trim()), &body);
            added = true;
        }
        out.rows.push(Row {
            kind: Kind::Rule,
            name: name.trim().to_string(),
            detail: first_line(&body),
            note: (!adds).then(|| "Already in your instructions".into()),
            adds,
        });
    }
    if added {
        if instructions.len() > MAX_INSTRUCTIONS {
            out.plan.skipped.push((
                "instructions".into(),
                "Your instructions would pass 64 KiB, so its rules were left out.".into(),
            ));
        } else {
            out.plan.instructions = Some(instructions);
        }
    }
    out
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn first_line(body: &str) -> String {
    short(
        body.lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_default(),
    )
}

/// The most characters a row's detail shows: about two lines of the install card.
const DETAIL_MAX: usize = 180;

/// `text` cut at a word to [`DETAIL_MAX`] characters, with `…` when cut.
fn short(text: &str) -> String {
    if text.chars().count() <= DETAIL_MAX {
        return text.to_string();
    }
    let cut: String = text.chars().take(DETAIL_MAX).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", cut.trim_end_matches([',', '.', ';', ':', ' ']))
}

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
#[path = "catalog_tests.rs"]
mod tests;
