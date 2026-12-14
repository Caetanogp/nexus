//! Claude Code: `~/.claude` (skills, commands, agents, `CLAUDE.md`, `settings.json`), `~/.claude.json`, and a project's
//! `.claude`, `CLAUDE.md` and `.mcp.json`.

use crate::rows::At;
use crate::{Found, Places, Scope, Source, files, mcp};

pub fn scan(places: &Places, out: &mut Vec<Found>) {
    let home = &places.home;
    let you = At {
        places,
        source: Source::ClaudeCode,
        scope: Scope::You,
    };
    let dir = home.join(".claude");
    you.skills(&dir.join("skills"), out);
    you.prompts(&dir.join("commands"), "Claude Code command", out);
    you.prompts(&dir.join("agents"), "Claude Code subagent", out);
    you.instructions(&dir.join("CLAUDE.md"), true, out);
    you.mcp_json(&dir.join("settings.json"), out);
    // Claude Code keeps servers added with `claude mcp add` here: the person's own, and each project's.
    let state =
        files::text(&home.join(".claude.json")).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let Some(state) = &state {
        you.mcp_rows(&home.join(".claude.json"), mcp::from_json(state), out);
    }
    let Some(project) = &places.project else { return };
    let here = At {
        places,
        source: Source::ClaudeCode,
        scope: Scope::Project,
    };
    let dir = project.join(".claude");
    here.skills(&dir.join("skills"), out);
    here.prompts(&dir.join("commands"), "Claude Code command", out);
    here.prompts(&dir.join("agents"), "Claude Code subagent", out);
    // The repository's own file: agents already read it there, so it is not picked.
    here.instructions(&project.join("CLAUDE.md"), false, out);
    here.instructions(&dir.join("CLAUDE.md"), false, out);
    here.mcp_json(&project.join(".mcp.json"), out);
    let key = project.display().to_string();
    if let Some(entry) = state
        .as_ref()
        .and_then(|state| state.get("projects"))
        .and_then(|p| p.get(&key))
    {
        here.mcp_rows(&home.join(".claude.json"), mcp::from_json(entry), out);
    }
}
