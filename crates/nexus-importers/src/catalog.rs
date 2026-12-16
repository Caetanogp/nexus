//! A setup from the Nexus catalog, mapped to what Nexus keeps, as a scan's rows are. Gateway's install answer carries
//! the setup's manifest: `{ "skills": [{ name, description, content, … }], "mcpServers": [{ name, transport,
//! command?, args?, url?, env? }], "rules": [{ name, content }] }`.
//!
//! - Skills become the person's skills. A name they already have is left alone.
//! - MCP servers become Settings' servers, with the `env` names to fill in and no values (the catalog keeps none).
//! - Rules are added to the person's instructions under a heading that names the item.
//!
//! An MCP server item (kind `mcp`) is one server: [`mcp_item`] reads it and, on a name clash, offers `<name>-2`.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::mcp::McpDraft;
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
            out.plan
                .skipped
                .push(("MCP server".into(), "Each server needs a valid name.".into()));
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
            out.plan
                .skipped
                .push(("MCP server".into(), "Each server needs a command or URL.".into()));
            continue;
        };
        let adds = servers.insert(draft.name.to_lowercase());
        let detail = launch(&draft);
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

/// An MCP server item (kind `mcp`) and how it would land in Nexus.
#[derive(Debug, Clone, PartialEq)]
pub struct McpOffer {
    /// The server under its own name, with the names of the values it needs and none of the values.
    pub draft: McpDraft,
    /// What runs: the command line, or the address.
    pub detail: String,
    /// What the import left out (an argument or a query that looked like a key).
    pub notes: Vec<String>,
    /// When Nexus already has a server with this name: the free name it can be added as instead (`<name>-2`).
    pub add_as: Option<String>,
}

impl McpOffer {
    /// The name it is added under: its own, or [`McpOffer::add_as`] on a clash.
    pub fn name(&self) -> &str {
        self.add_as.as_deref().unwrap_or(&self.draft.name)
    }

    /// The server to save, under [`McpOffer::name`].
    pub fn to_add(&self) -> McpDraft {
        McpDraft {
            name: self.name().to_string(),
            ..self.draft.clone()
        }
    }
}

/// The server in an MCP item's `manifest` (`{ "server": { name, transport, command?, args?, url?, env? } }`), against
/// the servers Nexus has. None when it has no usable name, command or address.
pub fn mcp_item(manifest: &Value, existing: &Existing) -> Option<McpOffer> {
    let entry = manifest.get("server")?;
    let name = mcp::server_name(&text(entry, "name"))?;
    let strings = |key: &str| -> Vec<String> {
        list(entry, key)
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let url = entry.get("url").and_then(Value::as_str).map(str::to_string);
    let command = entry.get("command").and_then(Value::as_str).map(str::to_string);
    // The values are asked for on the spot, so no "needs a value" note: only what the import left out.
    let (mut draft, notes) = mcp::finish(&name, command, strings("args"), url, Vec::new(), Vec::new())?;
    for secret in strings("env") {
        let secret = secret.trim().to_string();
        if !secret.is_empty() && !draft.secrets.contains(&secret) {
            draft.secrets.push(secret);
        }
    }
    let taken: BTreeSet<String> = existing.mcp_servers.iter().map(|n| n.to_lowercase()).collect();
    let add_as = taken
        .contains(&draft.name.to_lowercase())
        .then(|| free_name(&draft.name, &taken));
    Some(McpOffer {
        detail: launch(&draft),
        draft,
        notes,
        add_as,
    })
}

/// The `mcpServers` of a setup published from what Bring your setup imported, as Gateway's manifest takes them
/// (`{ name, transport, command?, args?, url?, env? }`), and the names of the servers left out with why. Gateway
/// refuses a whole publish for one bad server, so a server it would refuse stays out of the setup instead: a name
/// that is not a lower-case name once lowered, or a variable or header name it would not take. Values never travel.
pub fn publish_servers(servers: &[McpDraft]) -> (Vec<Value>, Vec<String>) {
    let mut out = Vec::new();
    let mut left = Vec::new();
    for draft in servers {
        let name = draft.name.to_lowercase();
        let named = !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.'));
        let (transport, stdio) = match (&draft.command, &draft.url) {
            (Some(_), None) => ("stdio", true),
            (None, Some(url)) if url.starts_with("https://") => ("http", false),
            _ => {
                left.push(format!(
                    "{}: only a command or an https address can be published",
                    draft.name
                ));
                continue;
            }
        };
        let env_ok = draft.secrets.iter().all(|secret| {
            !secret.is_empty()
                && secret.len() <= 64
                && secret.bytes().all(|b| {
                    if stdio {
                        b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'
                    } else {
                        b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
                    }
                })
        });
        if !named || !env_ok {
            left.push(format!("{}: its name or a value's name can't be published", draft.name));
            continue;
        }
        let mut entry = serde_json::Map::new();
        entry.insert("name".into(), Value::from(name));
        entry.insert("transport".into(), Value::from(transport));
        if let Some(command) = &draft.command {
            entry.insert("command".into(), Value::from(command.clone()));
            if !draft.args.is_empty() {
                entry.insert("args".into(), Value::from(draft.args.clone()));
            }
        }
        if let Some(url) = &draft.url {
            entry.insert("url".into(), Value::from(url.clone()));
        }
        if !draft.secrets.is_empty() {
            entry.insert("env".into(), Value::from(draft.secrets.clone()));
        }
        out.push(Value::Object(entry));
    }
    (out, left)
}

/// What adding a setup does, in one line each, for the install sheet (what it adds, what it runs, what it asks for).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effects {
    /// "2 skills, 1 MCP server and your instructions".
    pub adds: String,
    /// Each server's command line or address.
    pub runs: Vec<String>,
    /// Each value a server needs, by name.
    pub asks: Vec<String>,
}

/// What `plan` (a setup's [`Contents::plan`]) adds, runs and asks for.
pub fn effects(plan: &Plan) -> Effects {
    let mut parts = Vec::new();
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if !plan.skills.is_empty() {
        parts.push(count(plan.skills.len(), "skill", "skills"));
    }
    if !plan.mcp_servers.is_empty() {
        parts.push(count(plan.mcp_servers.len(), "MCP server", "MCP servers"));
    }
    if plan.instructions.is_some() {
        parts.push("your instructions".to_string());
    }
    let adds = match parts.len() {
        0 => String::new(),
        1 => parts.remove(0),
        _ => {
            let last = parts.pop().unwrap_or_default();
            format!("{} and {last}", parts.join(", "))
        }
    };
    let mut asks: Vec<String> = Vec::new();
    for secret in plan.mcp_servers.iter().flat_map(|server| &server.secrets) {
        if !asks.contains(secret) {
            asks.push(secret.clone());
        }
    }
    Effects {
        adds,
        runs: plan
            .mcp_servers
            .iter()
            .map(launch)
            .filter(|line| !line.is_empty())
            .collect(),
        asks,
    }
}

/// `<name>-2`, `<name>-3`… the first that `taken` (lowercase) does not hold.
pub fn free_name(name: &str, taken: &BTreeSet<String>) -> String {
    (2..)
        .map(|n| format!("{name}-{n}"))
        .find(|candidate| !taken.contains(&candidate.to_lowercase()))
        .unwrap_or_default()
}

/// A server's command line, or its address.
fn launch(draft: &McpDraft) -> String {
    match (&draft.command, &draft.url) {
        (Some(command), _) => std::iter::once(command.as_str())
            .chain(draft.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        (None, Some(url)) => url.clone(),
        (None, None) => String::new(),
    }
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
