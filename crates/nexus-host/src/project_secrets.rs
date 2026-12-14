//! A project's secrets on a cloud machine (nexus-workbench `project_env`). The host asks Nexus for them just in time,
//! with the machine's own Nexus key, each time a process that needs them starts:
//!
//! `POST /v1/cloud/machines/{machineId}/secrets` with `{ "phase": "setup" | "run" }`, answered
//! `{ "projectId", "phase", "env": { NAME: value } }`.
//!
//! `setup` is for the project's setup script: the organization's and the project's secrets. `run` is for
//! `.agents/resume` and the agents: the person's own too. Nexus decides the project from its own records, never from
//! this machine. The values live only in memory and in the environment of the process that gets them: never in a
//! file, a log or a message. A machine with no project, Nexus with projects off, and an older Nexus all answer 404:
//! no secrets, and the process starts as before. On a person's own server (no `cloud.json`) nothing is asked.

use std::path::{Path, PathBuf};

use futures::future::BoxFuture;
use nexus_client::Client;
use nexus_workbench::project_env::{self, Phase, Secrets};
use serde_json::{Value, json};

use crate::cloud::CloudFile;
use crate::files::Credentials;

/// Asks Nexus for the machine's project secrets, from the host's folder (`cloud.json`, `credentials`).
#[derive(Debug, Clone)]
pub struct FromNexus {
    pub cloud: PathBuf,
    pub credentials: PathBuf,
}

impl FromNexus {
    /// The source for the host whose folder is `dir`.
    pub fn in_dir(dir: &Path) -> FromNexus {
        FromNexus {
            cloud: dir.join("cloud.json"),
            credentials: dir.join(nexus_credentials::machine_key::CREDENTIALS_FILE),
        }
    }

    /// The secrets for `phase`. Ok and empty when this is no cloud machine or the machine has no project. An error is
    /// why they could not be had, in Nexus's words: it never holds a value.
    pub async fn fetch(&self, phase: Phase) -> Result<Secrets, String> {
        let Some(file) = CloudFile::load(&self.cloud) else {
            return Ok(Secrets::default());
        };
        let credentials = Credentials::load(&self.credentials).ok_or("the machine has no Nexus key")?;
        let gateway = file
            .gateway_url
            .clone()
            .filter(|url| !url.trim().is_empty())
            .unwrap_or_else(|| credentials.gateway.clone());
        let client = Client::new(crate::gateway::client_options(
            &gateway,
            Some(credentials.token.clone()),
        ));
        // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/cloud/machines/{}/secrets`).
        let answer = client
            .post(
                &format!("/v1/cloud/machines/{}/secrets", file.machine_id),
                json!({ "phase": phase.as_str() }),
            )
            .await;
        match answer {
            Ok(answer) => Ok(secrets_in(&answer)),
            Err(error) => refusal(error),
        }
    }
}

impl project_env::Source for FromNexus {
    fn env(&self, phase: Phase) -> BoxFuture<'static, Result<Secrets, String>> {
        let source = self.clone();
        Box::pin(async move { source.fetch(phase).await })
    }
}

/// The answer's `env`, as a process may take it ([`Secrets::new`]): a name that is not a usable variable, or a value
/// that is not text, is left out.
pub fn secrets_in(answer: &Value) -> Secrets {
    let pairs = answer
        .get("env")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())));
    Secrets::new(pairs)
}

/// No secrets on a 404 (no project, projects off, an older Nexus) and on a setup check's machine asking for a run's
/// (`secrets_phase_refused`: it runs no agent). Anything else is why they could not be had.
fn refusal(error: nexus_client::Error) -> Result<Secrets, String> {
    match error {
        nexus_client::Error::Core(core) if core.status == 404 => Ok(Secrets::default()),
        nexus_client::Error::Core(core) if core.code.as_deref() == Some("secrets_phase_refused") => {
            Ok(Secrets::default())
        }
        nexus_client::Error::Core(core) => Err(core.message),
        other => Err(other.to_string()),
    }
}

/// Adds the run's secrets to an agent's environment: only names it does not have yet, so the host's own variables
/// and the person's `agent.env` win. Answers how many were added.
pub fn add_to(env: &mut std::collections::HashMap<String, String>, secrets: &Secrets) -> usize {
    let added = secrets.absent_from(|name| env.contains_key(name));
    let count = added.len();
    env.extend(added);
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_gives_only_usable_text_values() {
        let answer = json!({
            "projectId": "prj_1",
            "phase": "run",
            "env": { "NPM_TOKEN": "a", "PATH": "/evil", "NUMBER": 3, "LD_PRELOAD": "x.so" },
        });
        let secrets = secrets_in(&answer);
        assert_eq!(secrets.pairs(), [("NPM_TOKEN".to_string(), "a".to_string())]);
        assert!(secrets_in(&json!({})).is_empty());
    }

    #[test]
    fn a_404_or_a_checks_run_is_no_secrets_and_the_rest_fail() {
        let core = |status: u16, code: Option<&str>| {
            nexus_client::Error::Core(Box::new(nexus_client::CoreError {
                status,
                message: "said".into(),
                code: code.map(str::to_string),
                interval: None,
                details: None,
            }))
        };
        assert_eq!(
            refusal(core(404, Some("machine_has_no_project"))),
            Ok(Secrets::default())
        );
        assert_eq!(refusal(core(404, None)), Ok(Secrets::default()));
        assert_eq!(
            refusal(core(403, Some("secrets_phase_refused"))),
            Ok(Secrets::default())
        );
        assert_eq!(refusal(core(403, Some("not_machine_token"))), Err("said".into()));
        assert_eq!(refusal(core(503, None)), Err("said".into()));
    }

    #[test]
    fn an_agent_keeps_its_own_variables() {
        let mut env = std::collections::HashMap::from([("GH_TOKEN".to_string(), "mine".to_string())]);
        let secrets = Secrets::new([
            ("GH_TOKEN".to_string(), "project".to_string()),
            ("NPM_TOKEN".to_string(), "npm".to_string()),
        ]);
        assert_eq!(add_to(&mut env, &secrets), 1);
        assert_eq!(env["GH_TOKEN"], "mine");
        assert_eq!(env["NPM_TOKEN"], "npm");
    }

    #[tokio::test]
    async fn a_host_that_is_no_cloud_machine_asks_nothing() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let source = FromNexus::in_dir(dir.path());
        assert_eq!(source.fetch(Phase::Run).await, Ok(Secrets::default()));
        // A cloud machine without its Nexus key cannot ask, and says so.
        std::fs::write(dir.path().join("cloud.json"), r#"{"machineId":"cm_1"}"#).unwrap_or_else(|e| panic!("{e}"));
        let why = source.fetch(Phase::Setup).await.err().unwrap_or_default();
        assert!(why.contains("no Nexus key"), "{why}");
    }
}
