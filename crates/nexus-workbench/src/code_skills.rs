//! The Code composer's inventory is read on the machine that runs the harness.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::event::{SessionAgent, Via};
use crate::harness::{SkillProbe, harness};
use crate::process::Spawn;
use crate::{Result, Workbench, agent_launch, plans};

pub const CALL: &str = "wb_code_skills";
pub const FEATURE: &str = "code-skills";
/// The host answers `source: "mcp"`. An older host ignores `source` and runs its full read, so ask only a host with this.
pub const MCP_FEATURE: &str = "code-skills-mcp";

/// What one read of the composer's inventory covers. Each source lands on its own, so a slow one never holds back a
/// fast one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// The harness's commands and skills: a live session's own, or a metadata probe's.
    #[default]
    Harness,
    /// The MCP prompts a live session reported: the session's own, or the project's last saved list. Never a probe.
    Mcp,
}

/// `wb_code_skills`' arguments: the target and the source it reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    #[serde(flatten)]
    pub target: Target,
    #[serde(default)]
    pub source: Source,
}

/// Claude Code names an MCP server's prompt `mcp__<server>__<prompt>` in its slash commands.
pub const MCP_PREFIX: &str = "mcp__";

/// The MCP prompts among a session's reported commands.
pub fn mcp_names(commands: &[String]) -> Vec<String> {
    commands
        .iter()
        .filter(|name| name.starts_with(MCP_PREFIX))
        .take(1000)
        .cloned()
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Target {
    Project {
        project_id: String,
        agent: SessionAgent,
        via: Via,
    },
    Session {
        thread_id: String,
    },
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub commands: Option<Vec<String>>,
    pub skills: Vec<String>,
    /// [`Source::Mcp`]'s answer: `mcp__<server>__<prompt>` names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<String>,
    /// The MCP names come from a saved list, not from a running session.
    #[serde(default, rename = "mcpSaved", skip_serializing_if = "std::ops::Not::not")]
    pub mcp_saved: bool,
}

/// Codex keeps the skills it scanned for each folder. A running session's periodic reads use that copy, and a probe
/// is a new process that scans anyway, so neither forces a rescan of the disk.
pub(crate) fn codex_params(cwd: &str) -> Value {
    json!({"cwds": [cwd], "forceReload": false})
}

/// At most this many probe processes run at once on a machine. Opening the slash menu in several places quickly
/// queues reads instead of starting an agent process for each.
static PROBES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

pub(crate) fn codex_names(result: &Value, cwd: &str) -> Option<Vec<String>> {
    let row = result
        .get("data")?
        .as_array()?
        .iter()
        .find(|row| row["cwd"].as_str() == Some(cwd))?;
    let skills = row["skills"].as_array()?;
    Some(
        skills
            .iter()
            .filter(|skill| skill["enabled"].as_bool() == Some(true))
            .filter_map(|skill| skill["name"].as_str().map(str::to_owned))
            .take(1000)
            .collect(),
    )
}

fn command_names(value: &Value) -> Option<Vec<String>> {
    Some(
        value
            .as_array()?
            .iter()
            .filter_map(|row| row["name"].as_str())
            .map(|name| name.strip_prefix('/').unwrap_or(name).to_owned())
            .take(1000)
            .collect(),
    )
}

pub(crate) fn acp_commands(update: &Value) -> Option<Vec<String>> {
    command_names(&update["availableCommands"])
}

/// A probe uses the same executable, account folder and work directory as the launch. It sends only initialization
/// and inventory requests, and never creates a turn. An ACP inventory needs a session and is handled by the driver.
async fn probe(kind: SkillProbe, mut spawn: Spawn) -> Result<Inventory> {
    let _slot = PROBES
        .acquire()
        .await
        .map_err(|_| "Skill reads are closed.".to_string())?;
    match kind {
        SkillProbe::Codex => {
            let cwd = spawn.cwd.to_string_lossy();
            let request = json!({"id": 2, "method": "skills/list", "params": codex_params(&cwd)});
            let (mut server, input) = plans::codex_server(spawn.program, spawn.env, None, &[request]);
            server.cwd = spawn.cwd.clone();
            let answer = plans::ask(&server, &input, &["2"], plans::codex_answer).await?;
            let skills = answer
                .get("2")
                .and_then(|answer| codex_names(answer, &cwd))
                .ok_or("Codex did not report skills for this folder.")?;
            Ok(Inventory {
                skills,
                ..Inventory::default()
            })
        }
        SkillProbe::Claude => {
            // Add the normal launch's project trust flags. Keep the probe out of conversation history, and start none
            // of the person's MCP servers: each is a process of its own, and the commands come from skills and
            // plugins. A running session reports its MCP prompts itself.
            let mut args: Vec<_> = plans::CLAUDE_PROBE[..6].iter().map(|arg| (*arg).to_owned()).collect();
            args.push("--no-session-persistence".into());
            args.push("--strict-mcp-config".into());
            args.append(&mut spawn.args);
            spawn.args = args;
            let init = json!({"type": "control_request", "request_id": "init", "request": {"subtype": "initialize"}});
            let answer = plans::ask(&spawn, &[init.to_string()], &["init"], plans::claude_answer).await?;
            let commands = answer.get("init").and_then(|body| command_names(&body["commands"]));
            Ok(Inventory {
                commands,
                ..Inventory::default()
            })
        }
    }
}

impl Workbench {
    /// Read a live session's own inventory when possible. From a draft or stopped session, use a metadata probe.
    pub async fn code_skills(&self, target: Target) -> Result<Inventory> {
        let scope = self.config().scope;
        if let Target::Session { thread_id } = &target
            && !self.shown(thread_id)
        {
            return Err("This session is outside the current scope.".into());
        }
        if let Target::Session { thread_id } = &target
            && let Some(live) = self.live(thread_id)
        {
            let (commands, agent) = {
                let state = live.state();
                let commands = state.capabilities.as_ref().and_then(|caps| caps.commands.clone());
                (commands, live.agent)
            };
            let skills = if harness(agent).session_features().skill_probe == Some(SkillProbe::Codex) {
                let record = self.record(thread_id)?;
                let cwd = self.workdir(&record).ok_or("No working folder for this session.")?;
                let answer = self.inspect(thread_id, &live, "skills", None).await?;
                codex_names(&answer, &cwd.to_string_lossy()).unwrap_or_default()
            } else {
                Vec::new()
            };
            if !self.live(thread_id).is_some_and(|current| Arc::ptr_eq(&current, &live))
                || !live.state().can_send_input()
                || !self.in_scope(&scope)
            {
                return Err("The agent process changed.".into());
            }
            return Ok(Inventory {
                commands,
                skills,
                ..Inventory::default()
            });
        }
        let Some((kind, spawn)) = self.blocking_skill_spawn(&target).await? else {
            return Ok(Inventory::default());
        };
        let result = probe(kind, spawn.clone()).await?;
        if let Target::Session { thread_id } = &target
            && self.live(thread_id).is_some()
        {
            return Err("The agent process started.".into());
        }
        if !self.in_scope(&scope) || self.blocking_skill_spawn(&target).await? != Some((kind, spawn)) {
            return Err("The agent's launch settings changed.".into());
        }
        Ok(result)
    }

    /// The MCP prompts for `target` ([`Source::Mcp`]): a live session's own report, else the last list a live session
    /// of the same project and agent reported. It never starts a process, so no MCP server starts for a "/".
    pub async fn code_mcp(&self, target: Target) -> Result<Inventory> {
        let (project_id, agent) = match &target {
            Target::Project { project_id, agent, .. } => (project_id.clone(), *agent),
            Target::Session { thread_id } => {
                if !self.shown(thread_id) {
                    return Err("This session is outside the current scope.".into());
                }
                if let Some(live) = self.live(thread_id) {
                    let commands = live
                        .state()
                        .capabilities
                        .as_ref()
                        .and_then(|caps| caps.commands.clone());
                    if let Some(commands) = commands {
                        return Ok(Inventory {
                            mcp: mcp_names(&commands),
                            ..Inventory::default()
                        });
                    }
                }
                let record = self.record(thread_id)?;
                (record.summary.project_id, record.summary.agent)
            }
        };
        let mcp = self.store().mcp_commands(&project_id, agent)?;
        Ok(Inventory {
            mcp_saved: !mcp.is_empty(),
            mcp,
            ..Inventory::default()
        })
    }

    /// Keeps a live session's reported MCP prompts as its project's list ([`Source::Mcp`]). An empty report keeps
    /// the last list: Claude Code reports while its MCP servers still connect, so an empty list is not proof that
    /// none is left.
    pub(crate) fn save_mcp_commands(&self, thread_id: &str, commands: &[String]) -> Result<()> {
        let names = mcp_names(commands);
        if names.is_empty() {
            return Ok(());
        }
        let record = self.record(thread_id)?;
        let store = self.store();
        if store.mcp_commands(&record.summary.project_id, record.summary.agent)? == names {
            return Ok(());
        }
        store.save_mcp_commands(
            &record.summary.project_id,
            record.summary.agent,
            &names,
            crate::now_ms(),
        )
    }

    /// The launch settings read the store, the account folders and the login shell's `PATH`. They run off the async
    /// workers, so a slow read never holds up session starts and other calls.
    async fn blocking_skill_spawn(&self, target: &Target) -> Result<Option<(SkillProbe, Spawn)>> {
        let (workbench, target) = (self.clone(), target.clone());
        tokio::task::spawn_blocking(move || workbench.skill_spawn(&target))
            .await
            .map_err(|error| format!("Could not read the agent's launch settings: {error}"))?
    }

    fn skill_spawn(&self, target: &Target) -> Result<Option<(SkillProbe, Spawn)>> {
        let (agent, via, project_id, folder, account, review) = match target {
            Target::Project { project_id, agent, via } => (*agent, *via, project_id.clone(), None, None, false),
            Target::Session { thread_id } => {
                let record = self.record(thread_id)?;
                let folder = self.workdir(&record).ok_or("No working folder for this session.")?;
                let review = self.worktree_of(&record).is_some_and(|tree| tree.review.is_some());
                (
                    record.summary.agent,
                    record.summary.via,
                    record.summary.project_id,
                    Some(folder),
                    record.summary.account,
                    review,
                )
            }
        };
        let Some(kind) = harness(agent).session_features().skill_probe else {
            return Ok(None);
        };
        let project = self
            .store()
            .project(&project_id)?
            .ok_or("This project is no longer open.")?;
        let cwd = folder.unwrap_or_else(|| Path::new(&project.path).to_path_buf());
        let mut env = self.inner.host.skill_environment();
        if via == Via::Subscription {
            let home = match account {
                Some(id) => Some(self.account_dir(agent, &id)?),
                None => self.active_choice_profile(agent),
            };
            if let Some((var, home)) = crate::accounts::account_variable(agent).zip(home) {
                env.insert(var.into(), home.to_string_lossy().into_owned());
            }
        }
        let args = if kind == SkillProbe::Claude {
            // A probe belongs to no session, so this computer's own trust answer applies.
            self.claude_trust_launch(agent, &project, &cwd, review, &[], "").args
        } else {
            Vec::new()
        };
        let program = agent_launch::find(agent, &env, &cwd).ok_or("The agent is not installed on this machine.")?;
        Ok(Some((
            kind,
            Spawn {
                program,
                env,
                cwd,
                args,
            },
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_requested_folder_and_only_enabled_skills() {
        let result = json!({"data": [
            {"cwd": "/other", "skills": [{"name": "wrong-folder", "enabled": true}]},
            {"cwd": "/work", "skills": [
                {"name": "fixture", "enabled": true, "path": "/work/.agents/skills/fixture/SKILL.md"},
                {"name": "disabled", "enabled": false},
                {"name": "unknown"},
                {"enabled": true}
            ]}
        ]});
        assert_eq!(codex_names(&result, "/work").expect("folder row"), ["fixture"]);
        assert_eq!(codex_names(&result, "/missing"), None);
        assert_eq!(
            codex_names(&json!({"data":[{"cwd":"/work","skills":[]}]}), "/work"),
            Some(vec![])
        );
    }

    #[test]
    fn a_request_without_a_source_reads_the_harness_and_mcp_names_keep_only_mcp_prompts() {
        let old: Request = serde_json::from_value(json!({"target": "session", "threadId": "t"})).expect("old request");
        assert_eq!(old.source, Source::Harness);
        let mcp: Request = serde_json::from_value(
            json!({"target": "project", "projectId": "p", "agent": "claude", "via": "subscription", "source": "mcp"}),
        )
        .expect("mcp request");
        assert_eq!(mcp.source, Source::Mcp);
        assert!(matches!(mcp.target, Target::Project { ref project_id, .. } if project_id == "p"));
        let reported = [
            "compact",
            "mcp__claude_ai_Notion__make-page",
            "vercel:deploy",
            "mcp_almost",
        ]
        .map(String::from);
        assert_eq!(mcp_names(&reported), ["mcp__claude_ai_Notion__make-page"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_probe_uses_the_launch_folder_and_profile_and_opens_no_thread() {
        let root = tempfile::tempdir().expect("temp folder");
        let script = root.path().join("codex-probe");
        let cwd = root.path().to_string_lossy();
        let code = format!(
            r#"#!/bin/sh
test "$PWD" = '{cwd}' && test "$CODEX_HOME" = 'fixture-profile' && test "$1" = app-server || exit 1
IFS= read -r init
IFS= read -r ready
IFS= read -r skills
case "$init" in *'"method":"initialize"'*) ;; *) exit 2 ;; esac
case "$ready" in *'"method":"initialized"'*) ;; *) exit 3 ;; esac
case "$skills" in *'"cwds":["{cwd}"]'*'"method":"skills/list"'*|*'"method":"skills/list"'*'"cwds":["{cwd}"]'*) ;; *) exit 4 ;; esac
printf '%s\n' '{{"id":2,"result":{{"data":[{{"cwd":"{cwd}","skills":[{{"name":"fixture","enabled":true}}]}}]}}}}'
"#
        );
        crate::process::write_fake_script(&script, &code);
        let found = probe(
            SkillProbe::Codex,
            Spawn {
                program: script,
                env: [("CODEX_HOME".into(), "fixture-profile".into())].into(),
                cwd: root.path().to_owned(),
                args: vec![],
            },
        )
        .await
        .expect("the probe reads the fixture's skills");
        assert_eq!(found.skills, ["fixture"]);
    }
}
