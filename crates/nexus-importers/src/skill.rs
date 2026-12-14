//! Skills, commands, subagents and prompts as Nexus skills: one `SKILL.md` with a `name` and a `description`.

use crate::files::{front_matter, get};

/// The open format's bound on a description.
const MAX_DESCRIPTION: usize = 1024;

/// A skill to save in Nexus (`POST /v1/skills` with `content`).
#[derive(Debug, Clone, PartialEq)]
pub struct SkillDraft {
    pub name: String,
    pub description: String,
    /// The whole `SKILL.md`: front matter with `name` and `description`, then the instructions.
    pub content: String,
}

/// A name in the open format's alphabet: 1 to 64 of `a-z`, `0-9` and single hyphens, none at either end.
/// `Review PR` becomes `review-pr`; None when nothing is left.
pub fn skill_name(raw: &str) -> Option<String> {
    let mut name = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            name.push(ch.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let mut name: String = name.trim_end_matches('-').chars().take(64).collect();
    while name.ends_with('-') {
        name.pop();
    }
    (!name.is_empty()).then_some(name)
}

/// The first line of prose in `body`, for a skill that has no description.
fn first_line(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("```"))
        .map(|line| line.chars().take(MAX_DESCRIPTION).collect())
}

/// Front matter keys Nexus keeps; any other key is left out and named in a note.
const KEPT: [&str; 2] = ["name", "description"];

/// `text` (a Markdown file, front matter optional) as a skill named from `fallback_name` when it names none.
/// `what` says what it was, for the description of last resort ("Claude Code command").
/// Answers None when no name can be made; the notes say what the import changed.
pub fn draft(text: &str, fallback_name: &str, what: &str) -> Option<(SkillDraft, Vec<String>)> {
    let (pairs, body) = front_matter(text);
    let name = get(&pairs, "name")
        .and_then(skill_name)
        .or_else(|| skill_name(fallback_name))?;
    let description = get(&pairs, "description")
        .map(|text| text.chars().take(MAX_DESCRIPTION).collect())
        .or_else(|| first_line(body))
        .unwrap_or_else(|| format!("Imported {what}."));
    let mut notes = Vec::new();
    let dropped: Vec<&str> = pairs
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| !KEPT.contains(key))
        .collect();
    if !dropped.is_empty() {
        notes.push(format!("Leaves out its {} settings.", dropped.join(", ")));
    }
    let content = format!(
        "---\nname: {name}\ndescription: {}\n---\n\n{}",
        yaml_line(&description),
        body.trim_start_matches('\n')
    );
    Some((
        SkillDraft {
            name,
            description,
            content,
        },
        notes,
    ))
}

/// A description as one YAML scalar: quoted when plain YAML would misread it.
fn yaml_line(text: &str) -> String {
    let text = text.replace(['\n', '\r'], " ");
    let plain = !text.is_empty()
        && !text.contains(": ")
        && !text.contains(" #")
        && !text.starts_with(|c: char| "!&*[]{}|>'\"%@`#,?:-".contains(c));
    if plain {
        text
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

#[cfg(test)]
#[path = "skill_tests.rs"]
mod tests;
