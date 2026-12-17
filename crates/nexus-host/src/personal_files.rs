//! `host_provision`'s `personal`: the person's own instructions and skills, from the app on their computer
//! (nexus-workbench's `personal_files`), written into each agent's folder on the cloud machine.
//!
//! - The instructions go in their own marked block of the agent's instructions file, beside the app's block, through
//!   [`crate::provision::marked_block_in`]. The rest of the file stays.
//! - Each skill goes in the agent's skills folder (`~/.claude/skills/<skill>/`), written whole: a temporary folder,
//!   then a rename. [`MANIFEST`] in that folder lists the skills this host wrote, so a skill the app no longer sends
//!   is removed. A skill the machine has of its own (not in the list) stays, and the app's skill of that name is not
//!   written.
//!
//! Each step is best effort: the report says how each agent went.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nexus_workbench::cloud_agent::{InstructionsFile, coding_cloud_agent};
use nexus_workbench::personal_files::{
    AgentFiles, BLOCK_BEGIN, BLOCK_END, PersonalFiles, agents, safe_skill_path, skills_dir,
};
use serde_json::{Map, Value, json};

/// The list of skills this host wrote, in the skills folder.
pub const MANIFEST: &str = ".nexus-personal.json";

/// Writes `personal` into the agents' folders (`instructions`: each instructions file and its folder). Answers each
/// agent's outcome by its id: `{ "claude": { "instructions": "written", "skills": 2, "removed": 1 } }`.
pub fn apply(instructions: &[(InstructionsFile, PathBuf)], personal: &PersonalFiles) -> Value {
    let mut report = Map::new();
    for files in &personal.agents {
        // Only the agents a cloud machine takes files for: an unknown id is refused.
        let Some(agent) = agents().find(|agent| agent.as_str() == files.agent) else {
            report.insert(files.agent.clone(), json!({ "refused": "unknown agent" }));
            continue;
        };
        let Some((file, folder)) = coding_cloud_agent(agent)
            .instructions()
            .and_then(|want| instructions.iter().find(|(file, _)| *file == want))
        else {
            report.insert(files.agent.clone(), json!({ "refused": "no instructions file" }));
            continue;
        };
        report.insert(files.agent.clone(), agent_apply(skills_dir(agent), file, folder, files));
    }
    Value::Object(report)
}

/// One agent's files: `skills_dir` is its skills folder's name in `folder`, if it has one.
fn agent_apply(skills_dir: Option<&str>, file: &InstructionsFile, folder: &Path, files: &AgentFiles) -> Value {
    let block = files
        .instructions
        .as_deref()
        .map(|text| text.trim_end_matches('\n'))
        .filter(|text| !text.trim().is_empty());
    let instructions = crate::provision::marked_block_in(folder, file.name, block, (BLOCK_BEGIN, BLOCK_END));
    let mut out = json!({ "instructions": instructions });
    if let Some(dir) = skills_dir {
        let (written, removed, outcome) = match crate::provision::folder_lock(folder) {
            Some(_held) => skills(&folder.join(dir), files),
            None => (0, 0, "failed"),
        };
        out["skills"] = json!(written);
        out["removed"] = json!(removed);
        if outcome != "ok" {
            out["skillsOutcome"] = json!(outcome);
        }
    }
    out
}

/// The skills in `root`: (written, removed, `ok` or what went wrong).
fn skills(root: &Path, files: &AgentFiles) -> (usize, usize, &'static str) {
    let mut by_skill: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    let mut outcome = "ok";
    for skill in &files.skills {
        if !safe_skill_path(&skill.path) {
            outcome = "refused a path";
            continue;
        }
        let (name, rest) = skill.path.split_once('/').unwrap_or((&skill.path, ""));
        by_skill.entry(name).or_default().push((rest, &skill.text));
    }
    let ours = read_manifest(root);
    if by_skill.is_empty() && ours.is_empty() {
        return (0, 0, outcome);
    }
    if std::fs::create_dir_all(root).is_err() {
        return (0, 0, "failed");
    }
    let mut removed = 0;
    for name in ours.iter().filter(|name| !by_skill.contains_key(name.as_str())) {
        if remove(&root.join(name)) {
            removed += 1;
        }
    }
    let mut kept = Vec::new();
    let mut written = 0;
    for (name, skill_files) in &by_skill {
        let target = root.join(name);
        let mine = ours.iter().any(|n| n == name);
        if !mine && target.symlink_metadata().is_ok() {
            // The machine's own skill of that name stays.
            outcome = "kept the machine's own skill";
            continue;
        }
        if write_skill(root, &target, skill_files) {
            written += 1;
            kept.push((*name).to_string());
        } else {
            outcome = "failed";
            if mine && target.exists() {
                kept.push((*name).to_string());
            }
        }
    }
    if write_manifest(root, &kept).is_err() {
        outcome = "failed";
    }
    (written, removed, outcome)
}

/// Writes one skill into a temporary folder beside `target`, then puts it in `target`'s place.
fn write_skill(root: &Path, target: &Path, files: &[(&str, &str)]) -> bool {
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("skill");
    let part = root.join(format!(".{name}.nexus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&part);
    let written = files.iter().all(|(rest, text)| {
        let path = part.join(rest);
        path.parent()
            .is_some_and(|parent| std::fs::create_dir_all(parent).is_ok())
            && crate::provision::replace_file(&path, text.as_bytes(), 0o644).is_ok()
    });
    if !written {
        let _ = std::fs::remove_dir_all(&part);
        return false;
    }
    remove(target);
    match std::fs::rename(&part, target) {
        Ok(()) => true,
        Err(_) => {
            let _ = std::fs::remove_dir_all(&part);
            false
        }
    }
}

/// Removes a skill folder (or a link in its place). Whether it was there.
fn remove(path: &Path) -> bool {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path).is_ok(),
        Ok(_) => std::fs::remove_file(path).is_ok(),
        Err(_) => false,
    }
}

fn read_manifest(root: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root.join(MANIFEST)) else {
        return Vec::new();
    };
    let names: Vec<String> = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| serde_json::from_value(value.get("skills")?.clone()).ok())
        .unwrap_or_default();
    // Only plain names: the list never reaches outside the folder.
    names
        .into_iter()
        .filter(|name| safe_skill_path(&format!("{name}/SKILL.md")))
        .collect()
}

fn write_manifest(root: &Path, names: &[String]) -> std::io::Result<()> {
    let path = root.join(MANIFEST);
    if names.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let text = serde_json::to_string_pretty(&json!({ "skills": names })).unwrap_or_default();
    crate::provision::replace_file(&path, format!("{text}\n").as_bytes(), 0o600)
}

#[cfg(test)]
#[path = "personal_files_tests.rs"]
mod tests;
