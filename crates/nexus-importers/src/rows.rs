//! Rows each tool's reader shares: a folder of skills, a folder of Markdown prompts, an instructions file and an MCP
//! config.

use std::path::Path;

use crate::files::{files_with, folders, nonblank, text};
use crate::{Found, Item, Places, Scope, Source, mcp, skill};

pub struct At<'a> {
    pub places: &'a Places,
    pub source: Source,
    pub scope: Scope,
}

impl At<'_> {
    fn row(&self, path: &Path, name: String, item: Item, notes: Vec<String>, picked: bool) -> Found {
        let origin = self.places.show(path);
        let key = match &item {
            Item::Mcp(draft) => format!("{origin}#{}", draft.name),
            _ => origin.clone(),
        };
        Found {
            key,
            source: self.source,
            scope: self.scope,
            name,
            origin,
            item,
            notes,
            picked,
        }
    }

    /// `<dir>/<name>/SKILL.md`: the open skill format.
    pub fn skills(&self, dir: &Path, out: &mut Vec<Found>) {
        for folder in folders(dir) {
            let file = folder.join("SKILL.md");
            let Some(content) = nonblank(&file) else { continue };
            let fallback = folder.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let Some((draft, mut notes)) = skill::draft(&content, fallback, "skill") else {
                continue;
            };
            let extra = files_with(&folder, &["md", "py", "sh", "js", "ts", "json", "txt"])
                .into_iter()
                .filter(|path| path != &file)
                .count();
            if extra > 0 {
                notes.push(format!(
                    "Brings SKILL.md only; {extra} other file{} in its folder stay here.",
                    if extra == 1 { "" } else { "s" }
                ));
            }
            out.push(self.row(&file, draft.name.clone(), Item::Skill(draft), notes, true));
        }
    }

    /// Markdown files under `dir` (commands, subagents, prompts), each as a skill. A file in a subfolder is named
    /// with it: `git/commit.md` is `git-commit`.
    pub fn prompts(&self, dir: &Path, what: &str, out: &mut Vec<Found>) {
        for file in files_with(dir, &["md"]) {
            let Some(content) = nonblank(&file) else { continue };
            let stem = file
                .strip_prefix(dir)
                .unwrap_or(&file)
                .with_extension("")
                .display()
                .to_string();
            let Some((draft, mut notes)) = skill::draft(&content, &stem, what) else {
                continue;
            };
            notes.insert(0, format!("A {what}, brought in as a skill."));
            out.push(self.row(&file, draft.name.clone(), Item::Skill(draft), notes, true));
        }
    }

    /// An instructions file, whole.
    pub fn instructions(&self, file: &Path, picked: bool, out: &mut Vec<Found>) {
        let Some(content) = nonblank(file) else { return };
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        out.push(self.row(file, name, Item::Instructions(content), Vec::new(), picked));
    }

    /// Cursor rules (`.mdc` or `.md`): each rule's body, its front matter left out.
    pub fn rules(&self, dir: &Path, out: &mut Vec<Found>) {
        for file in files_with(dir, &["mdc", "md"]) {
            let Some(content) = nonblank(&file) else { continue };
            let (pairs, body) = crate::files::front_matter(&content);
            if body.trim().is_empty() {
                continue;
            }
            let mut notes = Vec::new();
            let always = crate::files::get(&pairs, "alwaysApply").is_some_and(|v| v == "true");
            if let Some(globs) = crate::files::get(&pairs, "globs") {
                notes.push(format!(
                    "In Cursor it applied to {globs} only; in Nexus it applies everywhere."
                ));
            }
            let name = file
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            // A rule Cursor applied only on request or to some files is not picked: it may not suit every session.
            let picked = always || pairs.is_empty();
            out.push(self.row(&file, name, Item::Instructions(body.trim().to_string()), notes, picked));
        }
    }

    /// A JSON file's `mcpServers`.
    pub fn mcp_json(&self, file: &Path, out: &mut Vec<Found>) {
        let Some(value) = text(file).and_then(|text| serde_json::from_str(&text).ok()) else {
            return;
        };
        self.mcp_rows(file, mcp::from_json(&value), out);
    }

    pub fn mcp_rows(&self, file: &Path, servers: Vec<(String, mcp::McpDraft, Vec<String>)>, out: &mut Vec<Found>) {
        for (raw, draft, notes) in servers {
            // A server that lost an argument or its query needs a look before it runs.
            let picked = !notes.iter().any(|note| note.starts_with("Left out"));
            out.push(self.row(file, raw, Item::Mcp(draft), notes, picked));
        }
    }
}
