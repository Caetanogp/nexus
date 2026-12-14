//! Codex: `~/.codex` (`AGENTS.md`, `config.toml`'s `mcp_servers`, `skills`, `prompts`), and a project's `AGENTS.md`.

use crate::rows::At;
use crate::{Found, Places, Scope, Source, files, mcp};

pub fn scan(places: &Places, out: &mut Vec<Found>) {
    let you = At {
        places,
        source: Source::Codex,
        scope: Scope::You,
    };
    let dir = places.home.join(".codex");
    you.skills(&dir.join("skills"), out);
    you.prompts(&dir.join("prompts"), "Codex prompt", out);
    you.instructions(&dir.join("AGENTS.md"), true, out);
    let config = dir.join("config.toml");
    if let Some(text) = files::text(&config) {
        you.mcp_rows(&config, mcp::from_toml(&text), out);
    }
    let Some(project) = &places.project else { return };
    let here = At {
        places,
        source: Source::Codex,
        scope: Scope::Project,
    };
    // The repository's own file: Codex and Claude Code read it there, so it is not picked.
    here.instructions(&project.join("AGENTS.md"), false, out);
}
