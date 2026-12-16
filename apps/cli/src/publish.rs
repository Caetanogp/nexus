//! `nexus publish <path>`: put skills and rules on the Nexus catalog from any folder, without the desktop app. It is for
//! people who work in Claude Code, Codex or Cursor: their skills already sit in folders as SKILL.md files, and their
//! rules in CLAUDE.md or AGENTS.md.
//!
//! - What it reads ([`collect`]): a SKILL.md, a folder that holds one, or a folder of skill folders (its own
//!   subfolders, `skills/`, `.claude/skills/`, `.agents/skills/` and `.cursor/skills/`). A CLAUDE.md or AGENTS.md at
//!   the top becomes a rule. Nothing else is sent.
//! - Each skill is written to the person's own skills first, as `nexus skills import --update` does
//!   ([`crate::skills::write_skill`]): a setup names skills by id and version, and an unchanged file adds no version.
//! - Then one setup at `<site>/<handle>/setups/<slug>`: a new one, or the same slug updated with the new manifest.
//!   Gateway refuses anything that looks like a secret (the catalog's publish check), so a key is never published.
//! - Unlisted unless `--public`: the link works and installs, and nothing lists it. A rerun without `--public` never
//!   takes a public setup back to unlisted.
//! - It prints the link and the lines that install it in Claude Code, Codex and Cursor, the same lines the setup's
//!   page shows.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::cli::Cmd;
use crate::client::enc;
use crate::error::{CliError, Error, Result, usage};
use crate::json::{a, js_string, s};
use crate::skills::write_skill;

/// The summary's longest length, as the desktop app's publish cuts it.
const SUMMARY_MAX: usize = 280;
/// The file names shown after "Not sent", before "and N more".
const NOT_SENT_SHOWN: usize = 10;
/// The longest slug Gateway takes.
const SLUG_MAX: usize = 64;
/// Folders under the path that hold skill folders, as Claude Code, Codex and Cursor lay them out.
const SKILL_HOMES: [&str; 4] = ["skills", ".claude/skills", ".agents/skills", ".cursor/skills"];
/// Instruction files that become rules, with the rule's name suffix when both are there.
const RULE_FILES: [(&str, &str); 2] = [("AGENTS.md", "agents"), ("CLAUDE.md", "claude")];

/// What a path holds: SKILL.md files and rule files, in a stable order.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub skills: Vec<PathBuf>,
    pub rules: Vec<(String, PathBuf)>,
}

fn is_skill_file(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some("SKILL.md")
}

/// The SKILL.md files one level under `dir`, sorted. A missing folder has none.
fn skill_folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().join("SKILL.md"))
        .filter(|file| file.is_file())
        .collect();
    found.sort();
    found
}

/// What `path` holds. A file is a SKILL.md or a rule file; a folder with a SKILL.md is one skill; any other folder is
/// read for skill folders and rule files.
pub fn collect(path: &Path) -> Found {
    let mut found = Found::default();
    if path.is_file() {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if is_skill_file(path) {
            found.skills.push(path.to_path_buf());
        } else if let Some((_, suffix)) = RULE_FILES.iter().find(|(file, _)| file.eq_ignore_ascii_case(name)) {
            found.rules.push((suffix.to_string(), path.to_path_buf()));
        }
        return found;
    }
    let own = path.join("SKILL.md");
    if own.is_file() {
        found.skills.push(own);
        return found;
    }
    found.skills.extend(skill_folders(path));
    for home in SKILL_HOMES {
        for file in skill_folders(&path.join(home)) {
            if !found.skills.contains(&file) {
                found.skills.push(file);
            }
        }
    }
    for (file, suffix) in RULE_FILES {
        let rule = path.join(file);
        if rule.is_file() {
            found.rules.push((suffix.to_string(), rule));
        }
    }
    found
}

/// A slug from a name: lower case, runs of anything else as one hyphen, none at either end, at most [`SLUG_MAX`].
pub fn slug_of(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut slug: String = slug.trim_end_matches('-').chars().take(SLUG_MAX).collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

/// The folder a path names, for a slug when no skill names the setup: `.` is the working directory's own name.
fn folder_name(path: &Path) -> String {
    let dir = if path.is_file() { path.parent() } else { Some(path) };
    dir.and_then(|dir| std::fs::canonicalize(dir).ok())
        .and_then(|dir| dir.file_name().map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_default()
}

fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).or_else(|error| {
        let why = match error.kind() {
            std::io::ErrorKind::InvalidData => "the file is not valid UTF-8".to_string(),
            std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
            _ => error.to_string(),
        };
        usage(format!("Could not read {}: {why}", path.display()), None)
    })
}

/// One line, at most [`SUMMARY_MAX`] characters.
fn summary_of(text: &str) -> String {
    crate::skills::one_line(text).chars().take(SUMMARY_MAX).collect()
}

/// `<site>`: Nexus UI's address without `/app`, where public pages live.
fn site(cmd: &Cmd) -> String {
    let ui = cmd
        .config
        .ui_url
        .clone()
        .unwrap_or_else(|| nexus_client::config::ui_url(&cmd.config.url, &cmd.ctx.env_fn()));
    let ui = ui.trim_end_matches('/');
    ui.strip_suffix("/app").unwrap_or(ui).to_string()
}

/// The lines that install the setup in Claude Code, Codex and Cursor: the ones its page shows (web `setup-install.ts`).
pub fn install_lines(page: &str, skills: &[String], rules: &[String]) -> Vec<(&'static str, Vec<String>)> {
    let clients = [
        ("Claude Code", "~/.claude/skills"),
        ("Codex", "~/.agents/skills"),
        ("Cursor", "~/.cursor/skills"),
    ];
    clients
        .iter()
        .map(|(label, home)| {
            let mut lines: Vec<String> = skills
                .iter()
                .map(|name| {
                    format!(
                        "mkdir -p {home}/{name} && curl -fsSL {page}/skills/{name}/SKILL.md -o {home}/{name}/SKILL.md"
                    )
                })
                .collect();
            for rule in rules {
                lines.push(match *label {
                    "Claude Code" => format!(
                        "mkdir -p .claude/rules && curl -fsSL {page}/rules/{rule}.md -o .claude/rules/{rule}.md"
                    ),
                    "Codex" => format!("curl -fsSL {page}/rules/{rule}.md >> AGENTS.md"),
                    _ => format!(
                        "mkdir -p .cursor/rules && curl -fsSL {page}/cursor-rules/{rule}.md -o .cursor/rules/{rule}.mdc"
                    ),
                });
            }
            (*label, lines)
        })
        .collect()
}

fn no_catalog() -> Error {
    Error::Cli(CliError::new(
        "This Nexus has no catalog yet, so there is nowhere to publish.".to_string(),
    ))
}

pub fn publish_command(args: &[String], cmd: &Cmd) -> Result<i32> {
    let Some(path) = args.first().filter(|path| !path.is_empty()) else {
        return usage(
            "Usage: nexus publish <path> [--public] [--slug <slug>] [--title <title>]",
            Some(
                "The path is a SKILL.md, a skill folder, or a folder of skills with an optional CLAUDE.md or AGENTS.md.",
            ),
        );
    };
    let target = cmd.ctx.cwd.join(path);
    if !target.exists() {
        return usage(format!("Could not read {path}: no such file or directory"), None);
    }
    let found = collect(&target);
    if found.skills.is_empty() && found.rules.is_empty() {
        return usage(
            format!("Found nothing to publish in {path}."),
            Some(
                "Publish a SKILL.md, a folder that holds one, a folder of skill folders, or a CLAUDE.md or AGENTS.md.",
            ),
        );
    }

    // Read every file before anything is sent, so a bad file sends nothing.
    let skill_texts: Vec<String> = found.skills.iter().map(|file| read(file)).collect::<Result<_>>()?;
    let rule_texts: Vec<(String, String)> = found
        .rules
        .iter()
        .map(|(suffix, file)| read(file).map(|text| (suffix.clone(), text)))
        .collect::<Result<_>>()?;

    // The setups already published, which also tells whether this Gateway has a catalog.
    let mine = match cmd.core.get(nexus_client::profile::ITEMS) {
        Ok(mine) => mine,
        Err(Error::Core(core)) if core.status == 404 => return Err(no_catalog()),
        Err(error) => return Err(error),
    };

    let mut skills = Vec::new();
    let mut names = Vec::new();
    let mut descriptions = Vec::new();
    for (file, text) in found.skills.iter().zip(&skill_texts) {
        let (result, verb) = write_skill(cmd, text, true)?;
        let name = js_string(result["skill"].get("name"));
        let id = js_string(result["skill"].get("id"));
        let version = result["version"].get("version").and_then(Value::as_i64).unwrap_or(0);
        if !cmd.json {
            cmd.out(format!("{} {verb} skill {name}, version {version}.", cmd.style.ok));
            // Only SKILL.md is published. A skill folder's other files are named, as `nexus skills import` names them.
            let folder = file.parent().filter(|_| target.is_dir());
            let not_sent = folder.map(crate::skills::other_files).transpose()?.unwrap_or_default();
            if !not_sent.is_empty() {
                let more = match not_sent.len().saturating_sub(NOT_SENT_SHOWN) {
                    0 => String::new(),
                    rest => format!(" and {rest} more"),
                };
                let shown = not_sent.iter().take(NOT_SENT_SHOWN).cloned().collect::<Vec<_>>();
                cmd.out(format!(
                    "{} {name}: sent SKILL.md only. Not sent: {}{more}.",
                    cmd.style.warn,
                    shown.join(", ")
                ));
            }
        }
        descriptions.push(js_string(result["version"].get("description")));
        skills.push(json!({ "id": id, "version": version }));
        names.push(name);
    }

    let slug = match cmd.flag("slug") {
        Some(slug) => slug.to_string(),
        None if names.len() == 1 => names[0].clone(),
        None => slug_of(&folder_name(&target)),
    };
    if slug.is_empty() {
        return usage(
            "Could not make a slug from the folder's name.",
            Some("Name it: --slug my-setup"),
        );
    }
    // One instructions file is the rule `<slug>`; with both, `<slug>-agents` and `<slug>-claude`. Two files with the
    // same text are one rule.
    let mut rules: Vec<(String, String)> = Vec::new();
    for (suffix, text) in &rule_texts {
        if rules.iter().any(|(_, other)| other.trim() == text.trim()) {
            continue;
        }
        rules.push((suffix.clone(), text.clone()));
    }
    let rules: Vec<(String, String)> = if rules.len() == 1 {
        vec![(slug.clone(), rules.remove(0).1)]
    } else {
        rules
            .into_iter()
            .map(|(suffix, text)| (format!("{slug}-{suffix}"), text))
            .collect()
    };
    let rule_names: Vec<String> = rules.iter().map(|(name, _)| name.clone()).collect();

    let title = cmd.flag("title").map(String::from).unwrap_or_else(|| slug.clone());
    let summary = match descriptions.as_slice() {
        [one] if !one.trim().is_empty() => summary_of(one),
        _ => {
            let mut parts = Vec::new();
            if !names.is_empty() {
                parts.push(format!("Skills: {}.", names.join(", ")));
            }
            if !rule_names.is_empty() {
                parts.push(format!("Rules: {}.", rule_names.join(", ")));
            }
            summary_of(&parts.join(" "))
        }
    };
    let manifest = json!({
        "skills": skills,
        "rules": rules.iter().map(|(name, content)| json!({ "name": name, "content": content })).collect::<Vec<_>>(),
    });

    let existing = a(&mine, "items")
        .iter()
        .find(|item| s(item, "slug") == Some(slug.as_str()))
        .cloned();
    let public = cmd.has("public");
    let item = match &existing {
        Some(item) if s(item, "kind") != Some("setup") => {
            return usage(
                format!("You already published a {} named {slug}.", js_string(item.get("kind"))),
                Some("Pick another name: --slug my-setup"),
            );
        }
        Some(_) => {
            let mut body = json!({ "summary": summary, "manifest": manifest });
            if public {
                body["visibility"] = json!("public");
            }
            if let Some(title) = cmd.flag("title") {
                body["title"] = json!(title);
            }
            cmd.core
                .patch(&format!("{}/{}", nexus_client::profile::ITEMS, enc(&slug)), body)?
        }
        None => cmd.core.post(
            nexus_client::profile::ITEMS,
            json!({
                "slug": slug,
                "kind": "setup",
                "title": title,
                "summary": summary,
                "visibility": if public { "public" } else { "unlisted" },
                "manifest": manifest,
            }),
        )?,
    };

    let handle = s(&item, "handle").map(String::from);
    let visibility = js_string(item.get("visibility"));
    let page = handle
        .as_deref()
        .map(|handle| format!("{}/{handle}/setups/{slug}", site(cmd)));
    if cmd.json {
        return Ok(cmd.print(&json!({
            "item": item,
            "url": page,
            "skills": names,
            "rules": rule_names,
            "updated": existing.is_some(),
        })));
    }
    let verb = if existing.is_some() { "Updated" } else { "Published" };
    let version = js_string(item.get("version"));
    cmd.out(format!(
        "{} {verb} setup {slug}, version {version} ({visibility}).",
        cmd.style.ok
    ));
    let Some(page) = page else {
        cmd.out(format!(
            "{} It has no link until you pick a handle: Settings, Profile in Nexus.",
            cmd.style.warn
        ));
        return Ok(0);
    };
    cmd.out(format!("{} {}", cmd.style.arrow, cmd.style.cyan(&page)));
    for (label, lines) in install_lines(&page, &names, &rule_names) {
        cmd.out("");
        cmd.out(format!("Install in {label}:"));
        for line in lines {
            cmd.out(format!("  {line}"));
        }
    }
    if visibility != "public" {
        cmd.out("");
        cmd.out(format!(
            "Unlisted: anyone with the link can open and install it. To list it on your profile and in the catalog: {}",
            cmd.style.cyan(&format!("nexus publish {path} --public"))
        ));
    }
    Ok(0)
}

#[cfg(test)]
#[path = "publish_tests.rs"]
mod tests;
