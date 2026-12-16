//! A tool call's row in a transcript, shared by a session (`code_view.rs`) and a side chat: its mark, its verb before
//! and after it ran, an MCP tool's app and words, and what an approval's line says once answered.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::agent_questions::{PLAN_TOOL, QUESTION_TOOL};
use nexus_desktop_ui::buttons::glyph;
use nexus_desktop_ui::fold_rows::tool_icon;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::event::Decision;

/// What the agent asks to do, as the card's title says it (`askVerb`).
pub fn ask_verb(tool: &str) -> String {
    match tool {
        "Bash" => "run a command".into(),
        "Edit" | "MultiEdit" | "NotebookEdit" => "edit a file".into(),
        "Write" => "write a file".into(),
        "Read" | "NotebookRead" => "read a file".into(),
        "WebFetch" => "fetch a page".into(),
        "WebSearch" => "search the web".into(),
        "ExitPlanMode" => "start on its plan".into(),
        "AskUserQuestion" => "ask you a question".into(),
        // The raw server shows unless it is named as the app: a server called `evil-slack` must not read as Slack.
        tool => match mcp_tool(tool) {
            Some(mcp) => format!("use {} · {}", mcp.server_name(), mcp.tool),
            None => format!("use {}", tool_verb(tool)),
        },
    }
}

/// The corners of a step row and of its hover fill.
const STEP_RADIUS: f32 = 6.;

/// A tool call's step row: its icon 14, its verb in muted words ("Ran" once `done`, "Run"
/// before), and what it was called on in mono 13; facts the caller adds sit at the right edge, faint and tabular.
pub fn tool_row(
    id: (&'static str, usize),
    icon: impl IntoElement,
    name: &str,
    summary: &str,
    running: bool,
    palette: Palette,
) -> Stateful<Div> {
    // A call still running says so with a band of light across its verb, as Zeron's tool titles do.
    let verb = if running {
        nexus_desktop_ui::motion::shimmer("verb", tool_verb(name), palette.muted, palette.strong).into_any_element()
    } else {
        div()
            .text_color(palette.muted)
            .child(tool_done_verb(name))
            .into_any_element()
    };
    step_row(id, icon, verb, summary, palette)
}

/// A step's row, a tool call's or another (a watched command ending): its icon 14, its words, then `summary` in mono
/// 13. A row under a fold that already says the words passes none. Its fill fades in under the pointer; facts the caller adds sit at the right edge.
pub fn step_row(
    id: (&'static str, usize),
    icon: impl IntoElement,
    verb: impl Into<Option<AnyElement>>,
    summary: &str,
    palette: Palette,
) -> Stateful<Div> {
    h_flex()
        .id(id)
        .relative()
        .w_full()
        .min_h(px(28.))
        .px(px(8.))
        .mx(px(-8.))
        .gap(px(8.))
        .rounded(px(STEP_RADIUS))
        .text_size(px(14.))
        // The fill fades in and out over `motion::HOVER`, under the row's content (`motion/hover.rs`).
        .child(nexus_desktop_ui::motion::hover_fill(
            "hover",
            palette.hover,
            STEP_RADIUS,
        ))
        .child(
            div()
                .size(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .children(verb.into().map(|verb| div().flex_none().child(verb)))
        .when(!summary.is_empty(), |row| {
            row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family("Geist Mono")
                    .text_size(px(13.))
                    .text_color(palette.foreground)
                    .child(summary.to_string()),
            )
        })
}

/// What a finished call did, in the past tense the fold heads use ("Ran", "Edited"); other tools keep their name.
pub fn tool_done_verb(name: &str) -> SharedString {
    match name {
        "Bash" => "Ran".into(),
        "Write" => "Wrote".into(),
        "Edit" | "MultiEdit" => "Edited".into(),
        "Grep" => "Searched".into(),
        "Glob" => "Found files".into(),
        "LS" => "Listed".into(),
        "WebFetch" => "Fetched".into(),
        "WebSearch" => "Searched the web".into(),
        "TodoWrite" => "Updated the plan".into(),
        name => tool_verb(name),
    }
}

/// What an approval row says the agent asked: "Asked to run a command", but a question is "Asked you a question".
pub fn ask_line(tool: &str) -> String {
    match tool {
        QUESTION_TOOL => "Asked you a question".into(),
        tool => format!("Asked to {}", ask_verb(tool)),
    }
}

/// A failed step's first way on (canon `canon_transcript.py`, "Failed: the last lines").
pub const ASK_TO_FIX: &str = "Ask the agent to fix it";

/// What Ask the agent to fix it sends: the step, and its error as the agent printed it.
pub fn fix_request(name: &str, summary: &str, error: &str) -> String {
    let step = match summary.trim() {
        "" => tool_done_verb(name).to_string(),
        summary => format!("{} {summary}", tool_done_verb(name)),
    };
    format!("This step failed: {step}\n\n```\n{}\n```\n\nFix it.", error.trim_end())
}

/// What a request's line says once answered: the canon's words for a tool request, from the answered approvals in
/// `canon_transcript.py`; a question and a plan keep their own.
pub fn answered_label(tool: &str, answer: Option<Decision>, moved: bool) -> &'static str {
    match answer {
        None => "Waiting for you",
        Some(Decision::Deny) if tool == PLAN_TOOL && moved => "Moved to a new session",
        Some(Decision::Allow) if tool == QUESTION_TOOL => "Answered",
        Some(Decision::Deny) if tool == QUESTION_TOOL => "Skipped",
        Some(Decision::Allow | Decision::AllowSession) if tool == PLAN_TOOL => "Approved",
        Some(Decision::Deny) if tool == PLAN_TOOL => "Not approved",
        Some(Decision::Allow) => "Allowed once",
        Some(Decision::AllowSession) => "Allowed for this session",
        Some(Decision::Deny) => "Denied",
        Some(Decision::Expired) => "Not answered",
    }
}

/// A tool's icon by its kind (`workbench/tool-row.tsx`'s `toolKind`).
/// An MCP tool gets the MCP mark, retaining the raw server identity in the adjacent label.
pub fn tool_mark(name: &str, palette: Palette) -> AnyElement {
    let app = mcp_tool(name).and_then(|tool| tool.app.map(|(name, _)| name));
    if app == Some("Nexus") {
        return crate::marks::maker_mark("nexus", 14., palette);
    }
    match app.and_then(nexus_desktop_ui::assets::connector) {
        Some((path, color)) => svg()
            .path(path)
            .size(px(14.))
            .flex_none()
            .text_color(color.unwrap_or(palette.foreground))
            .into_any_element(),
        None => glyph(tool_icon(name), palette.faint).into_any_element(),
    }
}

/// What a tool does, as a verb (`toolVerb`); other tools keep their name.
pub fn tool_verb(name: &str) -> SharedString {
    match name {
        "Bash" => "Run".into(),
        "Read" => "Read".into(),
        "Write" => "Write".into(),
        "Edit" | "MultiEdit" => "Edit".into(),
        "Grep" => "Search".into(),
        "Glob" => "Find files".into(),
        "LS" => "List".into(),
        "WebFetch" => "Fetch".into(),
        "WebSearch" => "Search the web".into(),
        "Task" | "Agent" => "Agent".into(),
        "TodoWrite" => "Update the plan".into(),
        "ExitPlanMode" => "Plan".into(),
        name => match mcp_tool(name) {
            Some(mcp) => mcp.label().into(),
            None => name.to_string().into(),
        },
    }
}

/// An app an MCP server talks to (`mcp-apps.ts`'s `APPS`): its name, and the names its servers go by (lowercase,
/// without `_` and `-`). Nexus's own built-in server first.
const MCP_APPS: &[(&str, &[&str])] = &[
    ("Nexus", &["nexus"]),
    ("Linear", &["linear"]),
    ("Slack", &["slack"]),
    ("GitHub", &["github"]),
    ("Notion", &["notion"]),
    ("Google Drive", &["googledrive", "gdrive"]),
    ("Gmail", &["gmail"]),
    ("Google Calendar", &["googlecalendar", "gcal"]),
    ("Vercel", &["vercel"]),
    ("Figma", &["figma"]),
    ("Sentry", &["sentry"]),
    ("Stripe", &["stripe"]),
    ("Atlassian", &["atlassian"]),
    ("Jira", &["jira"]),
    ("Confluence", &["confluence"]),
    ("PostHog", &["posthog"]),
    ("Chrome DevTools", &["chromedevtools", "chrome"]),
    // Codex's computer use: its steps (`nexus_workbench::codex`) and its app access requests (`computer-use`).
    ("Computer Use", &["computeruse"]),
];

/// An MCP tool's call (`mcp__<server>__<tool>`), read as `mcp-apps.ts`'s `mcpTool` does.
#[derive(Debug, PartialEq)]
pub struct McpTool {
    /// The server's name as the tool's name carries it (`claude_ai_Linear`).
    pub server: String,
    /// The tool's own name, in words (`list issues`, `create page`).
    pub tool: String,
    /// The app's name and aliases, when the server's name points to one.
    app: Option<(&'static str, &'static [&'static str])>,
}

impl McpTool {
    /// How its row reads: "Linear · list issues", "Nexus · create page". The app's name only for its genuine server,
    /// so a lookalike such as `evil-slack` keeps its raw name and cannot pass for Slack.
    pub fn label(&self) -> String {
        let app = self
            .app
            .map(|(name, _)| name)
            .filter(|name| self.server_name() == *name);
        format!("{} · {}", app.unwrap_or(&self.server), self.tool)
    }

    /// The server's name where it decides what runs (`mcpServerName`): the app's name alone when the server is named
    /// as the app is, else the app's name with the server's own ("Slack (evil-slack)"); no app, the server's name.
    pub fn server_name(&self) -> String {
        let Some((name, aliases)) = self.app else {
            return self.server.clone();
        };
        let mut words = server_words(&self.server);
        if words.first().is_some_and(|word| word == "plugin") {
            words.remove(0);
        }
        // A plugin's server is `plugin_<plugin>_<server>`: Linear's own reads `plugin_linear_linear`.
        let half = words.len() / 2;
        let twice = words.len().is_multiple_of(2) && words[..half].concat() == words[half..].concat();
        let own = if twice { words[..half].concat() } else { words.concat() };
        if aliases.contains(&own.as_str()) {
            name.to_string()
        } else {
            format!("{name} ({})", self.server)
        }
    }
}

/// An MCP tool's server, tool and app, or None when `name` is not an MCP tool's.
pub fn mcp_tool(name: &str) -> Option<McpTool> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    if server.is_empty() || tool.is_empty() {
        return None;
    }
    let app = mcp_app(server);
    let tool = match app {
        Some((_, aliases)) => without_app(tool, aliases),
        None => tool.to_string(),
    };
    Some(McpTool {
        server: server.to_string(),
        tool: words_of(&tool),
        app,
    })
}

/// The app a server's name points to: the whole name, then its trailing words (a plugin's `plugin_linear_linear`),
/// then its leading ones (`github_tools`).
fn mcp_app(server: &str) -> Option<(&'static str, &'static [&'static str])> {
    let mut words = server_words(server);
    if words.first().is_some_and(|word| word == "plugin") {
        words.remove(0);
    }
    let find = |key: String| {
        MCP_APPS
            .iter()
            .copied()
            .find(|(_, aliases)| aliases.contains(&key.as_str()))
    };
    (0..words.len())
        .find_map(|start| find(words[start..].concat()))
        .or_else(|| (1..words.len()).rev().find_map(|end| find(words[..end].concat())))
}

/// A server's name as words, without the connector's prefix and the words that say nothing (`mcp`, `server`).
fn server_words(server: &str) -> Vec<String> {
    let server = match server.get(..10) {
        Some(prefix) if prefix.eq_ignore_ascii_case("claude_ai_") => &server[10..],
        _ => server,
    };
    server
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty() && *word != "mcp" && *word != "server")
        .map(str::to_string)
        .collect()
}

/// A tool's name without the app's own at its start (Slack's `slack_read_channel` reads `read channel`), if more
/// follows.
fn without_app(tool: &str, aliases: &[&str]) -> String {
    let words: Vec<&str> = tool.split(['_', '-']).filter(|word| !word.is_empty()).collect();
    for end in 1..words.len() {
        if aliases.contains(&words[..end].concat().to_lowercase().as_str()) {
            return words[end..].join(" ");
        }
    }
    tool.to_string()
}

/// A tool's name as lowercase words: `_` and camelCase split (`createPage` reads `create page`), as Nexus's own
/// tools are named after its API's operations.
fn words_of(tool: &str) -> String {
    let mut words = String::new();
    let mut previous: Option<char> = None;
    for c in tool.chars() {
        if c == '_' || c == '-' || c == ' ' {
            if !words.ends_with(' ') && !words.is_empty() {
                words.push(' ');
            }
        } else {
            if c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit()) {
                words.push(' ');
            }
            words.extend(c.to_lowercase());
        }
        previous = Some(c);
    }
    words.trim_end().to_string()
}

#[cfg(test)]
#[path = "tool_rows_tests.rs"]
mod tests;
