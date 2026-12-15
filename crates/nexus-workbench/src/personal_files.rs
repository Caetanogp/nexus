//! The person's own instructions and skills for their cloud machine: `host_provision`'s `personal`
//! ([`crate::provision::HostProvision::personal`]). The desktop app reads them from this computer ([`gather`]); the
//! host writes them into each agent's folder on the machine (nexus-host's `personal_files`).
//!
//! For each coding agent with an instructions file on a cloud machine ([`crate::cloud_agent::CloudAgent::instructions`]):
//!
//! - `instructions`: the text of the person's own instructions file here (Claude Code's `~/.claude/CLAUDE.md`,
//!   Codex's `$CODEX_HOME/AGENTS.md`), with each line that only imports a file (`@~/rules.md`) replaced by that
//!   file's text. On the machine it goes in its own marked block, [`BLOCK_BEGIN`] to
//!   [`BLOCK_END`], beside the app's block. None removes the block.
//! - `skills`: every file of each skill in the agent's skills folder here (`~/.claude/skills/<skill>/SKILL.md` and the
//!   files beside it), by its path under that folder. On the machine they go in the same folder. A skill this app wrote
//!   there before and no longer sends is removed; a skill the machine had of its own stays.
//!
//! What is read is bounded: [`MAX_FILE`] per file, [`MAX_TOTAL`] and [`MAX_FILES`] in all. A hidden file, a file whose
//! name says it holds a key, a file that is not UTF-8 text, and a file with a key or token in it stay here.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use nexus_agents::Agent;
use serde::{Deserialize, Serialize};

use crate::cloud_agent::coding_cloud_agent;

/// The first line of the person's own block in an agent's instructions file on a cloud machine.
pub const BLOCK_BEGIN: &str = "<!-- nexus-personal:begin. Your own instructions from your computer, copied by the Nexus app on every connect. -->";
/// Its last line.
pub const BLOCK_END: &str = "<!-- nexus-personal:end -->";

/// The largest file sent: a skill or an instructions file.
pub const MAX_FILE: usize = 256 * 1024;
/// The most bytes sent in all.
pub const MAX_TOTAL: usize = 2 * 1024 * 1024;
/// The most skill files sent in all.
pub const MAX_FILES: usize = 400;
/// How deep a skill's folders are read.
const MAX_DEPTH: usize = 4;

/// The person's files for every agent.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PersonalFiles {
    #[serde(default)]
    pub agents: Vec<AgentFiles>,
    /// What stayed on this computer, by path, for the app's log. Never sent.
    #[serde(skip)]
    pub left_out: Vec<String>,
}

/// One agent's instructions and skills.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentFiles {
    /// The agent's id (`claude`): parsed with [`Agent::parse`] where it is used.
    pub agent: String,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub skills: Vec<SkillFile>,
}

/// One file of a skill: its path under the skills folder (`review/SKILL.md`) and its text.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SkillFile {
    pub path: String,
    pub text: String,
}

/// Says how much is there, never the text.
impl std::fmt::Debug for PersonalFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let agents: Vec<_> = self
            .agents
            .iter()
            .map(|a| (a.agent.as_str(), a.instructions.is_some(), a.skills.len()))
            .collect();
        f.debug_struct("PersonalFiles")
            .field("agents", &agents)
            .field("left_out", &self.left_out.len())
            .finish()
    }
}

impl PersonalFiles {
    /// Every agent with nothing: what the machine gets when the person turned the copy off, so it removes what an
    /// earlier connect wrote.
    pub fn none() -> PersonalFiles {
        PersonalFiles {
            agents: agents()
                .map(|agent| AgentFiles {
                    agent: agent.as_str().into(),
                    ..AgentFiles::default()
                })
                .collect(),
            left_out: Vec::new(),
        }
    }
}

/// The coding agents whose files a cloud machine takes: those with an instructions file there.
pub fn agents() -> impl Iterator<Item = Agent> {
    Agent::ALL
        .into_iter()
        .filter(|agent| coding_cloud_agent(*agent).instructions().is_some())
}

/// The agent's skills folder name in its profile folder (`skills`), if it has one.
pub fn skills_dir(agent: Agent) -> Option<&'static str> {
    agent.entry().profile.skills
}

/// The agent's profile folder on this computer: its variable (`CODEX_HOME`) when set and not empty, else its folder
/// under `home`.
fn profile_here(agent: Agent, home: &Path, var: &dyn Fn(&str) -> Option<OsString>) -> PathBuf {
    let profile = &agent.entry().profile;
    profile
        .var
        .and_then(var)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(profile.dir))
}

/// The person's files on this computer, under `home` with `var` as the environment. Blocks on the disk.
pub fn gather(home: &Path, var: impl Fn(&str) -> Option<OsString>) -> PersonalFiles {
    let mut budget = Budget::default();
    let mut left_out = Vec::new();
    let mut out = Vec::new();
    for agent in agents() {
        let folder = profile_here(agent, home, &var);
        let Some(file) = coding_cloud_agent(agent).instructions() else {
            continue;
        };
        let md = folder.join(file.name);
        let instructions = match read_text(&md, &mut budget) {
            Read::Text(text) if !text.trim().is_empty() => {
                let base = md.parent().unwrap_or(&folder).to_path_buf();
                Some(inline_imports(&text, &base, home, 0, &mut budget, &mut left_out))
            }
            Read::Text(_) | Read::Missing => None,
            Read::Refused => {
                left_out.push(md.display().to_string());
                None
            }
        };
        let mut skills = Vec::new();
        if let Some(dir) = skills_dir(agent) {
            read_skills(&folder.join(dir), &mut budget, &mut skills, &mut left_out);
        }
        out.push(AgentFiles {
            agent: agent.as_str().into(),
            instructions,
            skills,
        });
    }
    PersonalFiles { agents: out, left_out }
}

#[derive(Default)]
struct Budget {
    bytes: usize,
    files: usize,
}

enum Read {
    Text(String),
    Missing,
    /// Too large, past the budget, not text, or it holds a secret.
    Refused,
}

fn read_text(path: &Path, budget: &mut Budget) -> Read {
    let Ok(meta) = std::fs::metadata(path) else {
        return Read::Missing;
    };
    if !meta.is_file() {
        return Read::Missing;
    }
    let size = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    if size > MAX_FILE || budget.bytes.saturating_add(size) > MAX_TOTAL {
        return Read::Refused;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Read::Missing;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Read::Refused;
    };
    if text.contains('\0') || looks_secret(&text) {
        return Read::Refused;
    }
    budget.bytes += text.len();
    Read::Text(text)
}

/// How deep `@` imports are followed.
const MAX_IMPORT_DEPTH: usize = 3;

/// `text` with each line that is only an import (`@~/notes/AGENTS.md`, `@rules.md`) replaced by that file's text,
/// since the path does not exist on the machine. A path is under `home` (`~/`), absolute, or relative to `base`. An
/// import that cannot be read stays as it is.
fn inline_imports(
    text: &str,
    base: &Path,
    home: &Path,
    depth: usize,
    budget: &mut Budget,
    left_out: &mut Vec<String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let import = line
            .trim()
            .strip_prefix('@')
            .filter(|path| !path.is_empty() && !path.contains(char::is_whitespace));
        let Some(import) = import.filter(|_| depth < MAX_IMPORT_DEPTH) else {
            out.push_str(line);
            continue;
        };
        let path = match import.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => base.join(import),
        };
        match read_text(&path, budget) {
            Read::Text(inner) => {
                let parent = path.parent().unwrap_or(base).to_path_buf();
                out.push_str(&inline_imports(&inner, &parent, home, depth + 1, budget, left_out));
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Read::Missing => out.push_str(line),
            Read::Refused => {
                left_out.push(path.display().to_string());
                out.push_str(line);
            }
        }
    }
    out
}

/// Each skill (a folder with a `SKILL.md`) under `root`, followed through symlinks, in name order.
fn read_skills(root: &Path, budget: &mut Budget, out: &mut Vec<SkillFile>, left_out: &mut Vec<String>) {
    for (name, path) in sorted_entries(root) {
        if hidden(&name) || !path.join("SKILL.md").is_file() {
            continue;
        }
        read_skill_dir(&path, &name, 1, budget, out, left_out);
    }
}

fn read_skill_dir(
    dir: &Path,
    rel: &str,
    depth: usize,
    budget: &mut Budget,
    out: &mut Vec<SkillFile>,
    left_out: &mut Vec<String>,
) {
    for (name, path) in sorted_entries(dir) {
        if hidden(&name) {
            continue;
        }
        let rel = format!("{rel}/{name}");
        if path.is_dir() {
            if depth < MAX_DEPTH {
                read_skill_dir(&path, &rel, depth + 1, budget, out, left_out);
            }
            continue;
        }
        if secret_name(&name) || budget.files >= MAX_FILES {
            left_out.push(path.display().to_string());
            continue;
        }
        match read_text(&path, budget) {
            Read::Text(text) => {
                budget.files += 1;
                out.push(SkillFile { path: rel, text });
            }
            Read::Missing => {}
            Read::Refused => left_out.push(path.display().to_string()),
        }
    }
}

fn sorted_entries(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<(String, PathBuf)> = read
        .flatten()
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .collect();
    entries.sort();
    entries
}

fn hidden(name: &str) -> bool {
    name.starts_with('.')
}

/// A file whose name says it holds a key or a password.
fn secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let ends = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".kdbx"];
    let starts = ["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa", "credentials", "secrets"];
    ends.iter().any(|end| lower.ends_with(end))
        || starts.iter().any(|start| lower.starts_with(start))
        || lower == "env"
        || lower.ends_with(".env")
}

/// Whether `text` holds a key or a token in a well-known shape: a provider key (`sk-…`), a GitHub, Slack, AWS or Nexus
/// token, or a private key block.
pub fn looks_secret(text: &str) -> bool {
    if text.contains("PRIVATE KEY-----") {
        return true;
    }
    const SHAPES: [(&str, usize); 12] = [
        ("sk-", 20),
        ("ghp_", 20),
        ("gho_", 20),
        ("ghu_", 20),
        ("ghs_", 20),
        ("ghr_", 20),
        ("github_pat_", 22),
        ("xoxb-", 10),
        ("xoxp-", 10),
        ("AKIA", 16),
        ("nxs_", 16),
        ("nxsa_", 16),
    ];
    let token = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    text.split(|c: char| !token(c)).any(|word| {
        SHAPES.iter().any(|(start, rest)| {
            word.strip_prefix(start)
                .is_some_and(|tail| tail.len() >= *rest && tail.chars().any(|c| c.is_ascii_digit()))
        })
    })
}

/// Whether `path` is a plain relative path inside a skills folder: `<skill>/<file>`, no `..`, no root, nothing hidden.
pub fn safe_skill_path(path: &str) -> bool {
    let path = Path::new(path);
    let mut parts = 0;
    for part in path.components() {
        match part {
            Component::Normal(name) => match name.to_str() {
                Some(name) if !hidden(name) && !name.contains('\\') => parts += 1,
                _ => return false,
            },
            _ => return false,
        }
    }
    (2..=MAX_DEPTH + 1).contains(&parts)
}

#[cfg(test)]
#[path = "personal_files_tests.rs"]
mod tests;
