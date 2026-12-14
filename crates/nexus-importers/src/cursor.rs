//! Cursor: `~/.cursor/mcp.json`, and a project's `.cursor/mcp.json`, `.cursor/rules` and `.cursorrules`.
//! Cursor keeps its User Rules in its own database, not in a file, so they are not found here.

use crate::rows::At;
use crate::{Found, Places, Scope, Source};

pub fn scan(places: &Places, out: &mut Vec<Found>) {
    let you = At {
        places,
        source: Source::Cursor,
        scope: Scope::You,
    };
    you.mcp_json(&places.home.join(".cursor").join("mcp.json"), out);
    let Some(project) = &places.project else { return };
    let here = At {
        places,
        source: Source::Cursor,
        scope: Scope::Project,
    };
    here.rules(&project.join(".cursor").join("rules"), out);
    here.instructions(&project.join(".cursorrules"), true, out);
    here.mcp_json(&project.join(".cursor").join("mcp.json"), out);
}
