//! "Bring your setup": what Claude Code, Cursor and Codex keep on this computer, mapped to what Nexus keeps.
//!
//! - Skills, commands, subagents and prompts become Nexus skills (one `SKILL.md` each).
//! - `CLAUDE.md`, `AGENTS.md` and Cursor rules become text for the person's Nexus instructions.
//! - MCP servers become Settings' MCP servers. A value from `env` or `headers` is never read into an import: only its
//!   name is kept, and the person types the value into Nexus afterwards.
//! - [`catalog`] maps a setup installed from the Nexus catalog the same way.
//!
//! [`scan`] reads the files. [`plan`] turns the rows the person picked into what to save. Neither writes anything.

pub mod catalog;
mod claude;
mod codex;
mod cursor;
mod files;
mod mcp;
pub mod mcp_preview;
pub mod plan;
mod rows;
mod skill;

use std::path::{Path, PathBuf};

pub use mcp::McpDraft;
pub use plan::{Existing, Plan, plan};
pub use skill::{SkillDraft, skill_name};

/// The tool a row was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    ClaudeCode,
    Cursor,
    Codex,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::ClaudeCode, Source::Cursor, Source::Codex];

    pub fn label(self) -> &'static str {
        match self {
            Source::ClaudeCode => "Claude Code",
            Source::Cursor => "Cursor",
            Source::Codex => "Codex",
        }
    }

    /// A short lowercase tag, for a renamed MCP server (`github-cursor`).
    pub fn tag(self) -> &'static str {
        match self {
            Source::ClaudeCode => "claude",
            Source::Cursor => "cursor",
            Source::Codex => "codex",
        }
    }
}

/// Where a row applies: everywhere the person works, or only in the project folder that was scanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    You,
    Project,
}

/// What a row becomes in Nexus.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Skill(SkillDraft),
    /// Text for the person's instructions.
    Instructions(String),
    Mcp(McpDraft),
}

impl Item {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Item::Skill(_) => "Skill",
            Item::Instructions(_) => "Instructions",
            Item::Mcp(_) => "MCP server",
        }
    }
}

/// One thing found on this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Stable within one scan: the file, and the server's name for an MCP server.
    pub key: String,
    pub source: Source,
    pub scope: Scope,
    /// The name the row shows.
    pub name: String,
    /// Where it was found, with the home folder written `~`.
    pub origin: String,
    pub item: Item,
    /// What the import changes or leaves out, in the person's words.
    pub notes: Vec<String>,
    /// Picked when the list opens. Off for a row that needs a look first.
    pub picked: bool,
}

/// The folders to look in.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// A project folder the person chose, for its `.claude`, `.cursor`, `CLAUDE.md` and `AGENTS.md`.
    pub project: Option<PathBuf>,
}

impl Places {
    /// `path` with the home folder written `~`.
    pub(crate) fn show(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}

/// Everything found, Claude Code first, then Cursor, then Codex; within each, skills, then instructions, then MCP
/// servers, as files and folders sort.
pub fn scan(places: &Places) -> Vec<Found> {
    let mut found = Vec::new();
    claude::scan(places, &mut found);
    cursor::scan(places, &mut found);
    codex::scan(places, &mut found);
    found.sort_by_key(|row| (row.source, rank(&row.item)));
    found
}

fn rank(item: &Item) -> u8 {
    match item {
        Item::Skill(_) => 0,
        Item::Instructions(_) => 1,
        Item::Mcp(_) => 2,
    }
}

/// The source's count of each kind, for the list's header: "3 skills, 1 instructions file, 2 MCP servers".
pub fn summary(found: &[Found], source: Source) -> String {
    let rows: Vec<&Found> = found.iter().filter(|row| row.source == source).collect();
    let count = |kind: u8| rows.iter().filter(|row| rank(&row.item) == kind).count();
    let parts: Vec<String> = [
        (count(0), "skill", "skills"),
        (count(1), "instructions file", "instructions files"),
        (count(2), "MCP server", "MCP servers"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
    .collect();
    if parts.is_empty() {
        "Nothing found".into()
    } else {
        parts.join(", ")
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
