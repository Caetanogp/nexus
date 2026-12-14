//! The person's agent context on a cloud machine: what their Nexus account says every agent should know, written where
//! Claude Code and Codex read it, at each session start. Nexus keeps it in the account so it follows the person to
//! every device and to sessions started from the phone or the API, as Claude Code, Codex and Cursor keep theirs.
//!
//! The host asks with the machine's own Nexus key:
//!
//! `POST /v1/cloud/machines/{machineId}/agent-context` with `{ "projectId"? }`, answered
//! `{ "sha256", "personal": { "text" }, "project": { "id", "name", "text" } | null, "skills": [...], "errors" }`.
//!
//! It writes:
//!
//! - The person's instructions as a marked block in each agent's own instructions file (Claude Code's
//!   `~/.claude/CLAUDE.md`, Codex's `~/.codex/AGENTS.md`), beside the app's block ([`crate::provision`]).
//! - The project's instructions as `CLAUDE.md` and `AGENTS.md` blocks in the folder above the repositories (the home
//!   folder: the repositories are cloned side by side there). Claude Code reads parent folders' `CLAUDE.md`. Codex
//!   reads `AGENTS.md` only from the repository's root down, so its own file gets the project's block too. A machine
//!   runs one session, so that file is the session's.
//! - Each skill as `<agent folder>/skills/<name>/SKILL.md`, with a `.nexus-skill` mark beside it. A folder without the
//!   mark is the person's own and is never touched. A skill the account no longer has is removed.
//!
//! The answer is kept in `agent-context.json` in the host's folder. The same hash next time writes nothing. When
//! Nexus cannot be reached, the files from last time stay, and the session's transcript says so. A 404 (an older
//! Nexus, or the feature off) changes nothing and says nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nexus_client::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cloud::CloudFile;
use crate::files::Credentials;
use crate::provision::{Places, marked_block_in};

/// The file in the host's folder that keeps the last answer.
pub const CACHE_FILE: &str = "agent-context.json";

/// How long a session start waits for Nexus before it uses the last copy.
const ASK_LIMIT: Duration = Duration::from_secs(10);

/// The mark beside a skill this host wrote.
const SKILL_MARK: &str = ".nexus-skill";

pub const PERSONAL_BEGIN: &str = "<!-- nexus-personal:begin. Your instructions from your Nexus account (Settings, Instructions). Nexus replaces this block. -->";
pub const PERSONAL_END: &str = "<!-- nexus-personal:end -->";
pub const PROJECT_BEGIN: &str = "<!-- nexus-project:begin. This project's instructions from Nexus (the project's Instructions). Nexus replaces this block. -->";
pub const PROJECT_END: &str = "<!-- nexus-project:end -->";

/// One set of instructions as Nexus answers it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instructions {
    #[serde(default)]
    pub text: String,
}

/// The project's instructions, with its name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub text: String,
}

/// One skill: `<name>/SKILL.md` holds `content`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub content: String,
}

/// Nexus's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub sha256: String,
    #[serde(default)]
    pub personal: Instructions,
    #[serde(default)]
    pub project: Option<Project>,
    #[serde(default)]
    pub skills: Vec<Skill>,
}

/// What is kept in [`CACHE_FILE`]: the answer, when it came, and the skills this host wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cached {
    pub context: Context,
    pub fetched_at_ms: i64,
    #[serde(default)]
    pub written_skills: Vec<String>,
}

/// What a session start did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Not a cloud machine, or Nexus has no agent context (404): nothing to do.
    Nothing,
    /// The same hash as last time: nothing written.
    Unchanged,
    /// Written, with what could not be.
    Written { failed: Vec<String> },
    /// Nexus could not be reached; the last copy stays (`at`, Unix milliseconds) or there is none.
    Unreachable { last: Option<i64>, why: String },
}

impl Outcome {
    /// The notice for the session's transcript, when the person should know.
    pub fn notice(&self) -> Option<String> {
        match self {
            Outcome::Unreachable { last: Some(at), .. } => Some(format!(
                "Nexus could not be reached, so this session uses your instructions and skills as of {}.",
                when(*at)
            )),
            Outcome::Unreachable { last: None, .. } => {
                Some("Nexus could not be reached, so this session starts without your instructions and skills.".into())
            }
            Outcome::Written { failed } if !failed.is_empty() => Some(format!(
                "Some of your instructions and skills could not be written on this machine: {}.",
                failed.join(", ")
            )),
            _ => None,
        }
    }
}

fn when(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|at| at.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "an earlier session".into())
}

/// Reads the context from Nexus and writes it, for the host whose folder is `dir` and whose files go at `places`.
pub async fn refresh(dir: &Path, places: Places, now_ms: i64) -> Outcome {
    let Some(file) = CloudFile::load(&dir.join("cloud.json")) else {
        return Outcome::Nothing;
    };
    let cache = dir.join(CACHE_FILE);
    let last = read_cache(&cache);
    let answer = match tokio::time::timeout(ASK_LIMIT, ask(dir, &file)).await {
        Ok(Ok(Some(answer))) => answer,
        Ok(Ok(None)) => return Outcome::Nothing,
        Ok(Err(why)) => return unreachable(last, why),
        Err(_) => return unreachable(last, format!("no answer in {} s", ASK_LIMIT.as_secs())),
    };
    let context: Context = match serde_json::from_value(answer) {
        Ok(context) => context,
        Err(error) => return unreachable(last, format!("an answer this host cannot read: {error}")),
    };
    tokio::task::spawn_blocking(move || apply_and_keep(&places, &cache, last, context, now_ms))
        .await
        .unwrap_or_else(|error| Outcome::Written {
            failed: vec![error.to_string()],
        })
}

fn unreachable(last: Option<Cached>, why: String) -> Outcome {
    eprintln!("nexus-host: agent context: Nexus could not be reached ({why})");
    Outcome::Unreachable {
        last: last.map(|cached| cached.fetched_at_ms),
        why,
    }
}

/// `POST /v1/cloud/machines/{id}/agent-context`. None on a 404.
async fn ask(dir: &Path, file: &CloudFile) -> Result<Option<Value>, String> {
    let credentials = Credentials::load(&dir.join(nexus_credentials::machine_key::CREDENTIALS_FILE))
        .ok_or("the machine has no Nexus key")?;
    let gateway = file
        .gateway_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| credentials.gateway.clone());
    let client = Client::new(crate::gateway::client_options(
        &gateway,
        Some(credentials.token.clone()),
    ));
    let project = file.project.as_ref().map(|project| project.project_id.clone());
    // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/cloud/machines/{}/agent-context`).
    let answer = client
        .post(
            &format!("/v1/cloud/machines/{}/agent-context", file.machine_id),
            json!({ "projectId": project }),
        )
        .await;
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(nexus_client::Error::Core(core)) if core.status == 404 => Ok(None),
        Err(nexus_client::Error::Core(core)) => Err(core.message),
        Err(other) => Err(other.to_string()),
    }
}

fn read_cache(path: &Path) -> Option<Cached> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes `context` unless the last copy has its hash, then keeps it. Blocks on files.
pub fn apply_and_keep(places: &Places, cache: &Path, last: Option<Cached>, context: Context, now_ms: i64) -> Outcome {
    if let Some(last) = &last
        && last.context.sha256 == context.sha256
        && !context.sha256.is_empty()
    {
        return Outcome::Unchanged;
    }
    let previous = last.map(|cached| cached.written_skills).unwrap_or_default();
    let (written_skills, failed) = apply(places, &context, &previous);
    let kept = Cached {
        context,
        fetched_at_ms: now_ms,
        written_skills,
    };
    let mut failed = failed;
    match serde_json::to_vec(&kept) {
        Ok(bytes) => {
            if let Err(error) = crate::provision::replace_file(cache, &bytes, 0o600) {
                failed.push(format!("{CACHE_FILE} ({error})"));
            }
        }
        Err(error) => failed.push(format!("{CACHE_FILE} ({error})")),
    }
    Outcome::Written { failed }
}

/// Writes every part of `context` at `places`. `previous` are the skills this host wrote last time. Answers the skills
/// it wrote now and what failed.
pub fn apply(places: &Places, context: &Context, previous: &[String]) -> (Vec<String>, Vec<String>) {
    let mut failed = Vec::new();
    let personal = block(&context.personal.text);
    let project = context
        .project
        .as_ref()
        .and_then(|project| block(&project.text).map(|text| project_block(&project.name, &text)));
    for (file, folder) in &places.instructions {
        if marked_block_in(folder, file.name, personal.as_deref(), (PERSONAL_BEGIN, PERSONAL_END)) == "failed" {
            failed.push(folder.join(file.name).display().to_string());
        }
        // Codex reads `AGENTS.md` only from the repository's root down: its own file carries the project's block.
        let codex = file.name == "AGENTS.md";
        let here = if codex { project.as_deref() } else { None };
        if marked_block_in(folder, file.name, here, (PROJECT_BEGIN, PROJECT_END)) == "failed" {
            failed.push(folder.join(file.name).display().to_string());
        }
    }
    // The folder above the repositories.
    for name in ["CLAUDE.md", "AGENTS.md"] {
        if marked_block_in(&places.home, name, project.as_deref(), (PROJECT_BEGIN, PROJECT_END)) == "failed" {
            failed.push(places.home.join(name).display().to_string());
        }
    }
    let mut written = Vec::new();
    let folders: Vec<PathBuf> = places
        .instructions
        .iter()
        .map(|(_, folder)| folder.join("skills"))
        .collect();
    for skill in &context.skills {
        if !usable_name(&skill.name) {
            failed.push(format!("skill {}", skill.name));
            continue;
        }
        let mut ok = true;
        for skills in &folders {
            if let Err(why) = write_skill(skills, skill) {
                failed.push(format!("skill {} ({why})", skill.name));
                ok = false;
            }
        }
        if ok {
            written.push(skill.name.clone());
        }
    }
    for gone in previous
        .iter()
        .filter(|name| !context.skills.iter().any(|skill| &skill.name == *name))
    {
        if !usable_name(gone) {
            continue;
        }
        for skills in &folders {
            remove_skill(&skills.join(gone));
        }
    }
    (written, failed)
}

/// The block's text: None for none.
fn block(text: &str) -> Option<String> {
    let text = text.trim_end_matches('\n');
    (!text.trim().is_empty()).then(|| text.to_string())
}

fn project_block(name: &str, text: &str) -> String {
    if name.trim().is_empty() {
        return text.to_string();
    }
    format!("# Project: {}\n\n{text}", name.trim())
}

/// A skill's folder name: what the SKILL.md format allows, lowercase letters, digits and `-`, 1 to 64.
fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
}

fn write_skill(skills: &Path, skill: &Skill) -> Result<(), String> {
    let folder = skills.join(&skill.name);
    let mark = folder.join(SKILL_MARK);
    if folder.exists() && !mark.is_file() {
        return Err("the machine has a skill of that name of its own".into());
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let file = folder.join("SKILL.md");
    if std::fs::read(&file).is_ok_and(|now| now == skill.content.as_bytes()) {
        return Ok(());
    }
    crate::provision::replace_file(&file, skill.content.as_bytes(), 0o644).map_err(|e| e.to_string())?;
    let note = format!("{} {}\n", skill.id, skill.version);
    crate::provision::replace_file(&mark, note.as_bytes(), 0o644).map_err(|e| e.to_string())
}

/// Removes a skill folder this host wrote: never one without the mark.
fn remove_skill(folder: &Path) {
    if folder.join(SKILL_MARK).is_file() {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// After an agent session opens, tells Nexus which skills it was given (`POST /v1/skill-loads`). Claude Code and
/// Codex only; best effort: a refusal is logged, never a failed start.
pub async fn record_loads(client: &Client, dir: &Path, agent: &str, session_id: &str) {
    let surface = match agent {
        "claude" => "nexus_claude",
        "codex" => "nexus_codex",
        _ => return,
    };
    let Some(cached) = read_cache(&dir.join(CACHE_FILE)) else {
        return;
    };
    let skills: Vec<Value> = cached
        .context
        .skills
        .iter()
        .filter(|skill| cached.written_skills.contains(&skill.name))
        .map(|skill| json!({ "skillId": skill.id, "version": skill.version }))
        .collect();
    if skills.is_empty() {
        return;
    }
    let body = json!({ "surface": surface, "sessionId": session_id, "skills": skills });
    if let Err(error) = client.post("/v1/skill-loads", body).await {
        eprintln!("nexus-host: agent context: Nexus did not record the skills given to {agent}: {error}");
    }
}

#[cfg(test)]
#[path = "agent_context_tests.rs"]
mod tests;
