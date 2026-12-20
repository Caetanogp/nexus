//! A cloud machine's heartbeat. On a cloud machine, Gateway writes `~/.nexus/host/cloud.json`
//! (`{ "machineId", "gatewayUrl" }`) and the host's own Nexus key (`credentials`) when it creates the machine. Then
//! every minute the host tells Gateway what its sessions do, and Gateway decides when the machine sleeps, and when it
//! restarts on a bigger size after the system ran out of memory:
//!
//! `POST /v1/cloud/machines/{machineId}/activity` with
//! `{ "busy", "agentIdleSince", "interactedAt", "oomKills", "nextRunAt" }` (times in RFC 3339, null when there is none).
//! `nextRunAt` is when the machine's next scheduled run is due: Gateway wakes a sleeping machine for it, and the host's
//! once-a-minute tick starts the run (nexus-workbench `schedules`). An older Gateway ignores the field.
//!
//! On a person's own server there is no `cloud.json`, and the host sends nothing.
//!
//! The machine's own setup. When Gateway made the machine for a session on a GitHub repository, for a
//! person GitHub lets read it, `cloud.json` also has `"setup": { "repo": "<owner/name>", "grant": "<sealed>" }`. The
//! host then clones the repository and runs the project's setup script at boot, with no app connected (nexus-workbench
//! `cloud_setup`). Its GitHub token comes from Gateway ([`GatewayToken`]):
//!
//! `POST /v1/cloud/machines/{machineId}/setup-token` with `{ "grant" }` and the machine's own Nexus token, answered
//! `{ "repo", "token" }`: a GitHub App token that may only read that repository, for an hour at most.
//!
//! When the app that started the session brings its own host (a developer build), Gateway writes the setup as
//! `"heldSetup": { "forHost": "<version>", "setup": { ... } }` instead ([`HeldSetup`]): only that exact host runs it,
//! once the app installed it, so the image's older host clones nothing.
//!
//! A machine made for a project names all its repositories, primary first, each with its own grant:
//! `"setup": { "repo", "grant", "repos": [{ "repo", "grant" }, ...] }`. `repo` and `grant` are the primary's, as an
//! older host reads them. The host clones the others beside the primary, each with its own token.
//!
//! A machine made for a session that started from a project also names the project and its saved setup script:
//! `"project": { "projectId", "version", "script", "folder" }`. The script runs in the project's folder once every
//! repository is cloned, as a setup check's does. `script` is null when the project has no saved script: the Nexus
//! default runs. A repository's own `.agents/setup` never runs. `folder` names the project's folder under the home
//! folder: every repository is cloned into it, and the session starts there, as in the desktop's own copy of a
//! project. Missing (an older Gateway), the repositories go side by side in the home folder.
//!
//! Start timing. The host also tells Gateway when the clone is done (`POST /v1/cloud/machines/{machineId}/clone-done`,
//! not for a saved copy) and when an agent first acts on a thread (`POST .../first-action`), each with no body and
//! the machine's own Nexus token. Gateway only measures with them. An older Gateway answers 404, which is ignored.
//!
//! The grant is no credential by itself: Gateway sealed it for this machine, and it works only with the machine's
//! own Nexus token. The token is kept in memory only, and never written or printed.
//!
//! A machine made for a session that may push also has a push grant: `"push": { "grant": "<sealed>" }`. The host
//! then points git's helper at itself, sets the author and keeps a token for the agents' `gh` ([`crate::git_push`]).
//! The token for a push is never on this machine's disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_client::Client;
use nexus_workbench::cloud_setup::{Checkout, Sibling, TokenError, TokenSource};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::files::Credentials;
use crate::server::{Heartbeat, Server};

/// How often the host sends its heartbeat.
pub const HEARTBEAT: Duration = Duration::from_secs(60);

/// The cgroup v2 memory events of the host's own group, and the kernel's counters for the whole system.
pub const MEMORY_EVENTS: &str = "/sys/fs/cgroup/memory.events";
pub const VMSTAT: &str = "/proc/vmstat";

/// What Gateway wrote on the machine at create.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudFile {
    pub machine_id: String,
    /// The Gateway to tell. When it is missing, the one the host signed in to.
    #[serde(default)]
    pub gateway_url: Option<String>,
    /// The machine's own setup at boot, when Gateway asked for one. [`CloudFile::load`] also puts a [`HeldSetup`] for
    /// this host here.
    #[serde(default)]
    pub setup: Option<SetupFile>,
    /// A setup that waits for one exact host version ([`HeldSetup`]).
    #[serde(default)]
    pub held_setup: Option<HeldSetup>,
    /// A setup check's project, version and script, when Gateway made the machine for one ([`crate::setup_check`]).
    #[serde(default)]
    pub check: Option<crate::setup_check::CheckFile>,
    /// The project a session started from, and its saved setup script, when Gateway made the machine for one
    /// ([`ProjectFile`]).
    #[serde(default)]
    pub project: Option<ProjectFile>,
    /// The machine's git push at boot, when Gateway made it for a session that may push ([`PushFile`]).
    #[serde(default)]
    pub push: Option<PushFile>,
}

/// `cloud.json`'s `heldSetup`: `{ "forHost", "setup" }`. Gateway writes it instead of `setup` when the app that
/// started the session brings its own host (`holdSetup`). The host baked into the machine's image knows no such key, so
/// it clones nothing. The app's host, once the app installed it, reads it as its setup: only a host whose version is
/// exactly `forHost` does. So a change to the boot setup runs on a fresh machine before any image has it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldSetup {
    pub for_host: String,
    pub setup: SetupFile,
}

/// `cloud.json`'s `project`: the project a session started from, and the project's saved setup script and its version.
/// Both are null when the project has no saved script: the Nexus default runs.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFile {
    pub project_id: String,
    #[serde(default)]
    pub version: Option<i32>,
    #[serde(default)]
    pub script: Option<String>,
    /// The project's folder under the home folder, named for the project: every repository is cloned into it, and the
    /// session starts there. Missing or null (an older Gateway): the repositories go in the home folder.
    #[serde(default)]
    pub folder: Option<String>,
}

/// `cloud.json`'s `push`: Gateway's sealed grant for the session's repositories. It is no credential: it opens only
/// at Gateway, only for this machine's own Nexus token, and only while the session is open ([`crate::git_push`]).
#[derive(Clone, PartialEq, Deserialize)]
pub struct PushFile {
    pub grant: String,
}

impl std::fmt::Debug for PushFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushFile").finish_non_exhaustive()
    }
}

/// `cloud.json`'s `setup`: the primary repository, its grant and its base branch (null or missing: the default
/// branch), and a project's repositories in order.
#[derive(Clone, PartialEq, Deserialize)]
pub struct SetupFile {
    pub repo: String,
    pub grant: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub repos: Vec<SetupRepo>,
}

/// GitHub's `owner/name`, Gateway's grant for the repository's token, its base branch (null or missing: the default
/// branch) and its folder's name (missing: the repository's name). An older Gateway sends neither.
#[derive(Clone, PartialEq, Deserialize)]
pub struct SetupRepo {
    pub repo: String,
    pub grant: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
}

impl SetupRepo {
    /// Where its clone goes and which branch it checks out.
    pub fn checkout(&self) -> Checkout {
        Checkout {
            folder: self.folder.clone(),
            branch: self.branch.clone(),
        }
    }
}

impl std::fmt::Debug for SetupFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupFile")
            .field("repo", &self.repo)
            .field("branch", &self.branch)
            .field("repos", &self.repos)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for SetupRepo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupRepo")
            .field("repo", &self.repo)
            .field("branch", &self.branch)
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

impl SetupFile {
    /// The repositories to check out, primary first: `repos` when given, else `repo` alone at `branch`. A repository
    /// that is not GitHub's `owner/name`, or is named twice, is left out. None when the primary is not one.
    pub fn repositories(&self) -> Option<Vec<SetupRepo>> {
        let primary = SetupRepo {
            repo: self.repo.clone(),
            grant: self.grant.clone(),
            branch: self.branch.clone(),
            folder: None,
        };
        let listed = if self.repos.is_empty() {
            vec![primary]
        } else {
            self.repos.clone()
        };
        if !listed.first().is_some_and(|first| valid_repo(&first.repo)) {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        Some(
            listed
                .into_iter()
                .filter(|entry| valid_repo(&entry.repo) && seen.insert(entry.repo.to_ascii_lowercase()))
                .collect(),
        )
    }
}

impl CloudFile {
    /// None on a machine that is not a cloud machine, or with a file that cannot be read. A setup held for this host
    /// ([`HeldSetup`]) is its setup.
    pub fn load(path: &Path) -> Option<CloudFile> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str::<CloudFile>(&text)
            .ok()
            .filter(|file| !file.machine_id.trim().is_empty())
            .map(|file| file.for_host(crate::VERSION))
    }

    /// The file as host `version` reads it: a setup held for exactly that version becomes the setup.
    fn for_host(mut self, version: &str) -> CloudFile {
        if self.setup.is_none()
            && let Some(held) = self.held_setup.take_if(|held| held.for_host == version)
        {
            self.setup = Some(held.setup);
        }
        self
    }

    /// The project's saved setup script, if any. A setup check runs the script it checks. Else a project session runs
    /// its project's saved script. A blank script is none, and none runs the Nexus default.
    pub fn setup_script(&self) -> Option<String> {
        let script = match (&self.check, &self.project) {
            (Some(check), _) => check.script.clone(),
            (None, Some(project)) => project.script.clone(),
            (None, None) => None,
        };
        script.filter(|script| !script.trim().is_empty())
    }
}

/// Pairs this server with the person `client` signs in as (`POST /v1/cloud/machines/pair`) and writes `paired`
/// ([`crate::files::Paths::paired`]): the line out then dials Gateway as this machine. Answers its id.
pub async fn pair(client: &Client, gateway: &str, name: &str, paired: &Path) -> Result<String, String> {
    let answer = client
        .post("/v1/cloud/machines/pair", json!({ "name": name }))
        .await
        .map_err(|e| format!("Could not pair this server: {e}"))?;
    let id = answer["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("Gateway paired this server but did not say its id")?;
    let file = json!({ "machineId": id, "gatewayUrl": gateway });
    crate::files::save_private(paired, &format!("{file}\n"))?;
    Ok(id.to_string())
}

/// The `oom_kill` count in `memory.events` or `/proc/vmstat` text (both write `oom_kill <n>` on a line of its own).
pub fn oom_kills_in(text: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("oom_kill"), Some(count)) => count.parse().ok(),
            _ => None,
        }
    })
}

/// How many processes the kernel killed for want of memory: the host's cgroup first, else the whole system.
pub fn oom_kills(memory_events: &Path, vmstat: &Path) -> u64 {
    [memory_events, vmstat]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok().and_then(|text| oom_kills_in(&text)))
        .unwrap_or(0)
}

fn rfc3339(ms: Option<i64>) -> Value {
    ms.and_then(chrono::DateTime::from_timestamp_millis)
        .map(|time| Value::String(time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)))
        .unwrap_or(Value::Null)
}

/// The heartbeat's body.
pub fn body(beat: &Heartbeat, oom_kills: u64) -> Value {
    json!({
        "busy": beat.busy,
        "agentIdleSince": rfc3339(beat.agent_idle_since),
        "interactedAt": rfc3339(beat.interacted_at),
        "oomKills": oom_kills,
        "nextRunAt": rfc3339(beat.next_run_at),
        "heldUntil": rfc3339(beat.held_until),
    })
}

/// Where the heartbeat reads from.
#[derive(Debug, Clone)]
pub struct Sources {
    pub cloud: PathBuf,
    pub credentials: PathBuf,
    pub memory_events: PathBuf,
    pub vmstat: PathBuf,
}

/// Sends one heartbeat, if this is a cloud machine with a Nexus key. The files are read each time: Gateway may write
/// them after the host started. An error is only logged: the next minute tries again.
pub async fn beat(server: &Server, sources: &Sources) {
    let Some(file) = CloudFile::load(&sources.cloud) else {
        return;
    };
    let Some(credentials) = Credentials::load(&sources.credentials) else {
        eprintln!("nexus-host: a cloud machine without its Nexus key; no heartbeat");
        return;
    };
    let gateway = file
        .gateway_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| credentials.gateway.clone());
    let beat = match server.heartbeat() {
        Ok(beat) => beat,
        Err(error) => {
            eprintln!("nexus-host: heartbeat: {error}");
            return;
        }
    };
    let client = Client::new(crate::gateway::client_options(
        &gateway,
        Some(credentials.token.clone()),
    ));
    let body = body(&beat, oom_kills(&sources.memory_events, &sources.vmstat));
    // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/cloud/machines/{}/activity`).
    if let Err(error) = client
        .post(&format!("/v1/cloud/machines/{}/activity", file.machine_id), body)
        .await
    {
        eprintln!("nexus-host: heartbeat: {error}");
    }
}

/// How often the host looks for `cloud.json` before it starts the machine's own setup: the cloud provider may write it after the
/// host started.
pub(crate) const SETUP_LOOK: Duration = Duration::from_secs(2);

/// Starts the machine's own setup once `cloud.json` is there and names one ([`SetupFile`]); returns at once when it
/// names none. It also gives the repository's `.agents/resume` its environment ([`HeadlessHost::resume_env`]). The state is saved in `state` (`~/.nexus/host/setup.json`).
pub async fn begin_setup(
    server: Arc<Server>,
    host: Arc<crate::gateway::HeadlessHost>,
    sources: Sources,
    state: PathBuf,
) {
    let file = loop {
        if let Some(file) = CloudFile::load(&sources.cloud) {
            break file;
        }
        tokio::time::sleep(SETUP_LOOK).await;
    };
    let Some(mut repos) = file.setup.as_ref().and_then(SetupFile::repositories) else {
        return;
    };
    let primary = repos.remove(0);
    let history_secrets = host.history_secrets().cloned();
    let token = |grant: String| {
        if let Some(secrets) = &history_secrets {
            secrets.remember([grant.as_str()]);
        }
        Arc::new(GatewayToken {
            sources: sources.clone(),
            grant,
            history_secrets: history_secrets.clone(),
        })
    };
    let siblings = repos
        .into_iter()
        .map(|entry| Sibling {
            checkout: entry.checkout(),
            repo: entry.repo,
            token: token(entry.grant),
        })
        .collect();
    server.api.set_cloud_setup_checkout(primary.checkout());
    // `.agents/resume` waits until `agent.env` contains an allowed pair.
    let report_secrets = host.upload_secrets();
    server.api.set_cloud_resume_env(Arc::new(move || host.resume_env()));
    // The setup script and `.agents/resume` get the project's secrets, asked of Nexus as each starts.
    server
        .api
        .set_cloud_project_env(Arc::new(crate::project_secrets::FromNexus {
            cloud: sources.cloud.clone(),
            credentials: sources.credentials.clone(),
        }));
    // A setup check, or a session started from a project, runs the project's saved script when it has one, else the
    // Nexus default. A check also reports how it went.
    server.api.set_cloud_setup_script(file.setup_script());
    // A session started from a project clones every repository into the project's folder, and starts there.
    server
        .api
        .set_cloud_project_folder(file.project.as_ref().and_then(|project| project.folder.clone()));
    let repo = primary.repo.clone();
    server
        .api
        .begin_cloud_setup(primary.repo, siblings, state, token(primary.grant));
    if file.check.is_some()
        && let Some(secrets) = report_secrets
    {
        nexus_task::spawn(crate::setup_check::watch(server, sources, file, repo, secrets));
    }
}

/// GitHub's `owner/name`: two names of letters, digits, `-`, `_` and `.`.
pub(crate) fn valid_repo(repo: &str) -> bool {
    let name = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['-', '.'])
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    matches!(repo.split_once('/'), Some((owner, name_part)) if name(owner) && name(name_part))
}

/// The setup's GitHub token, asked of Gateway with the machine's own Nexus token and the grant each time: a retry
/// gets a new one.
pub struct GatewayToken {
    sources: Sources,
    grant: String,
    history_secrets: Option<crate::secrets::HistorySecrets>,
}

impl TokenSource for GatewayToken {
    fn done(&self) -> BoxFuture<'static, ()> {
        let (sources, grant) = (self.sources.clone(), self.grant.clone());
        Box::pin(async move {
            let Some(file) = CloudFile::load(&sources.cloud) else {
                return;
            };
            let Some(credentials) = Credentials::load(&sources.credentials) else {
                return;
            };
            let gateway = file
                .gateway_url
                .clone()
                .filter(|url| !url.trim().is_empty())
                .unwrap_or_else(|| credentials.gateway.clone());
            let client = Client::new(crate::gateway::client_options(
                &gateway,
                Some(credentials.token.clone()),
            ));
            // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/cloud/machines/{}/setup-done`).
            let ended = client
                .post(
                    &format!("/v1/cloud/machines/{}/setup-done", file.machine_id),
                    json!({ "grant": grant }),
                )
                .await;
            if let Err(error) = ended {
                eprintln!("nexus-host: could not end the setup's grant: {error}");
            }
        })
    }

    fn clone_done(&self) -> BoxFuture<'static, ()> {
        let sources = self.sources.clone();
        Box::pin(async move { report_step(&sources, Step::Clone).await })
    }

    fn token(&self) -> BoxFuture<'static, Result<String, TokenError>> {
        let (sources, grant) = (self.sources.clone(), self.grant.clone());
        let history_secrets = self.history_secrets.clone();
        Box::pin(async move {
            let file =
                CloudFile::load(&sources.cloud).ok_or_else(|| TokenError::Failed("cloud.json is gone".into()))?;
            let credentials = Credentials::load(&sources.credentials)
                .ok_or_else(|| TokenError::Failed("the machine has no Nexus key".into()))?;
            let gateway = file
                .gateway_url
                .clone()
                .filter(|url| !url.trim().is_empty())
                .unwrap_or_else(|| credentials.gateway.clone());
            let client = Client::new(crate::gateway::client_options(
                &gateway,
                Some(credentials.token.clone()),
            ));
            // Inline, so scripts/api-requirement.mjs reads the operation (`POST /v1/cloud/machines/{}/setup-token`).
            let answer = client
                .post(
                    &format!("/v1/cloud/machines/{}/setup-token", file.machine_id),
                    json!({ "grant": grant }),
                )
                .await
                .map_err(token_error)?;
            let token = answer
                .get("token")
                .and_then(Value::as_str)
                .filter(|token| !token.is_empty())
                .ok_or_else(|| TokenError::Withdrawn("Gateway gave no token for the repository".into()))?;
            if let Some(secrets) = history_secrets {
                secrets.remember([token]);
            }
            Ok(token.to_string())
        })
    }
}

/// Tells Gateway a step of this machine's start (`clone-done`, `first-action`), to time it. Best effort: a machine
/// with no `cloud.json` or Nexus key says nothing, an older Gateway answers 404 and that is no error, and any other
/// failure is only logged. The calls hold no grant and no credential beyond the machine's own Nexus token.
async fn report_step(sources: &Sources, step: Step) {
    let Some(file) = CloudFile::load(&sources.cloud) else {
        return;
    };
    let Some(credentials) = Credentials::load(&sources.credentials) else {
        return;
    };
    let gateway = file
        .gateway_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| credentials.gateway.clone());
    let client = Client::new(crate::gateway::client_options(
        &gateway,
        Some(credentials.token.clone()),
    ));
    // Inline, so scripts/api-requirement.mjs reads the operations
    // (`POST /v1/cloud/machines/{}/clone-done`, `POST /v1/cloud/machines/{}/first-action`).
    let sent = match step {
        Step::Clone => {
            client
                .post(&format!("/v1/cloud/machines/{}/clone-done", file.machine_id), json!({}))
                .await
        }
        Step::FirstAction => {
            client
                .post(
                    &format!("/v1/cloud/machines/{}/first-action", file.machine_id),
                    json!({}),
                )
                .await
        }
    };
    match sent {
        Ok(_) => {}
        Err(nexus_client::Error::Core(core)) if core.status == 404 => {}
        Err(error) => eprintln!("nexus-host: could not report the start's {}: {error}", step.name()),
    }
}

#[derive(Clone, Copy)]
enum Step {
    Clone,
    FirstAction,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Clone => "clone",
            Step::FirstAction => "first action",
        }
    }
}

/// Tells Gateway an agent did its first action on a thread of this machine ([`report_step`]).
pub async fn first_action(sources: Sources) {
    report_step(&sources, Step::FirstAction).await;
}

/// Gateway's refusal: a 403 or 404 means the grant is not good any more, so the app clones instead; anything else is
/// a failure Try again may get past. Only Gateway's words: they never hold a token.
fn token_error(error: nexus_client::Error) -> TokenError {
    match error {
        nexus_client::Error::Core(core) if matches!(core.status, 403 | 404 | 409) => {
            TokenError::Withdrawn(core.message.clone())
        }
        nexus_client::Error::Core(core) => TokenError::Failed(core.message.clone()),
        error @ nexus_client::Error::Transport(_) => TokenError::Failed(format!("Gateway did not answer: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_oom_kill_count_from_either_file() {
        let events = "low 0\nhigh 0\nmax 12\noom 3\noom_kill 2\noom_group_kill 0\n";
        assert_eq!(oom_kills_in(events), Some(2));
        let vmstat = "pgfault 1234\noom_kill 7\nnr_free_pages 5\n";
        assert_eq!(oom_kills_in(vmstat), Some(7));
        // `oom_group_kill` and `oom` are other counters.
        assert_eq!(oom_kills_in("oom 3\noom_group_kill 4\n"), None);
    }

    #[test]
    fn the_cgroup_comes_first_and_the_system_is_the_fallback() {
        let dir = std::env::temp_dir().join(format!("nh-oom-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let events = dir.join("memory.events");
        let vmstat = dir.join("vmstat");
        std::fs::write(&vmstat, "oom_kill 9\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(oom_kills(&events, &vmstat), 9);
        std::fs::write(&events, "oom 1\noom_kill 1\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(oom_kills(&events, &vmstat), 1);
        assert_eq!(oom_kills(&dir.join("none"), &dir.join("none")), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_body_is_the_contracts() {
        let beat = Heartbeat {
            busy: false,
            agent_idle_since: Some(1_700_000_000_000),
            interacted_at: None,
            next_run_at: None,
            held_until: None,
        };
        assert_eq!(
            body(&beat, 2),
            json!({
                "busy": false,
                "agentIdleSince": "2023-11-14T22:13:20.000Z",
                "interactedAt": null,
                "oomKills": 2,
                "nextRunAt": null,
                "heldUntil": null,
            })
        );
        let scheduled = Heartbeat {
            next_run_at: Some(1_700_000_060_000),
            held_until: Some(1_700_003_600_000),
            ..beat
        };
        assert_eq!(body(&scheduled, 0)["nextRunAt"], "2023-11-14T22:14:20.000Z");
        assert_eq!(body(&scheduled, 0)["heldUntil"], "2023-11-14T23:13:20.000Z");
    }

    #[test]
    fn only_a_github_repository_is_set_up() {
        assert!(valid_repo("acme/web"));
        assert!(valid_repo("acme-inc/web.app_2"));
        for bad in [
            "acme",
            "acme/",
            "/web",
            "acme/web/x",
            "-x/web",
            "acme/..",
            "acme/w b",
            "../web",
        ] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }

    #[test]
    fn a_refused_grant_leaves_the_clone_to_the_app() {
        let refused = |status: u16| {
            nexus_client::Error::Core(Box::new(nexus_client::CoreError {
                status,
                message: "no".into(),
                code: None,
                interval: None,
                details: None,
            }))
        };
        assert_eq!(token_error(refused(403)), TokenError::Withdrawn("no".into()));
        assert_eq!(token_error(refused(404)), TokenError::Withdrawn("no".into()));
        assert_eq!(token_error(refused(502)), TokenError::Failed("no".into()));
    }

    fn cloud_file(text: &str) -> CloudFile {
        serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}"))
    }

    /// A setup held for a host is that host's setup alone: the image's older host clones nothing, and the app's host
    /// sets the machine up once the app installed it.
    #[test]
    fn a_held_setup_is_only_its_hosts() {
        let text = r#"{"machineId":"m1",
            "heldSetup":{"forHost":"0.15.2+hst-1","setup":{"repo":"acme/web","grant":"g","branch":"develop"}},
            "project":{"projectId":"prj_abcdefghijkl","folder":"Web app"}}"#;
        let mine = cloud_file(text).for_host("0.15.2+hst-1");
        let setup = mine.setup.as_ref().unwrap_or_else(|| panic!("no setup"));
        assert_eq!(setup.repo, "acme/web");
        assert_eq!(setup.branch.as_deref(), Some("develop"));
        assert_eq!(mine.held_setup, None);
        assert_eq!(
            mine.project.and_then(|project| project.folder).as_deref(),
            Some("Web app")
        );

        for other in ["0.15.2-internal.541", "0.15.2+hst-2", "0.15.2"] {
            let theirs = cloud_file(text).for_host(other);
            assert!(theirs.setup.is_none(), "{other} would set the machine up");
        }

        // A plain setup stays the setup, whatever else the file holds.
        let both = cloud_file(
            r#"{"machineId":"m1","setup":{"repo":"acme/app","grant":"g"},
                "heldSetup":{"forHost":"0.15.2+hst-1","setup":{"repo":"acme/web","grant":"g"}}}"#,
        )
        .for_host("0.15.2+hst-1");
        assert_eq!(both.setup.map(|setup| setup.repo).as_deref(), Some("acme/app"));
    }

    /// The host reads its own version when it loads the file.
    #[test]
    fn load_reads_a_setup_held_for_this_host() {
        let dir = std::env::temp_dir().join(format!("nh-heldsetup-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("cloud.json");
        let held = |version: &str| {
            format!(
                r#"{{"machineId":"m1","heldSetup":{{"forHost":"{version}","setup":{{"repo":"acme/web","grant":"g"}}}}}}"#
            )
        };
        std::fs::write(&path, held(crate::VERSION)).unwrap_or_else(|e| panic!("{e}"));
        let setup = CloudFile::load(&path).and_then(|file| file.setup);
        assert_eq!(setup.map(|setup| setup.repo).as_deref(), Some("acme/web"));
        std::fs::write(&path, held("0.0.1-other")).unwrap_or_else(|e| panic!("{e}"));
        assert!(CloudFile::load(&path).is_some_and(|file| file.setup.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_session_runs_its_project_saved_script() {
        let file = cloud_file(
            r#"{"machineId":"m1","setup":{"repo":"acme/web","grant":"g"},
                "project":{"projectId":"prj_abcdefghijkl","version":4,"script":"make deps","folder":"Web app"}}"#,
        );
        assert_eq!(
            file.project,
            Some(ProjectFile {
                project_id: "prj_abcdefghijkl".into(),
                version: Some(4),
                script: Some("make deps".into()),
                folder: Some("Web app".into()),
            })
        );
        // An older Gateway names no folder: the repositories go in the home folder.
        let older = cloud_file(r#"{"machineId":"m1","project":{"projectId":"prj_abcdefghijkl"}}"#);
        assert_eq!(older.project.and_then(|project| project.folder), None);
        assert_eq!(file.setup_script(), Some("make deps".into()));
        // No saved script, or a blank one: the Nexus default runs.
        for project in [
            r#"{"projectId":"prj_abcdefghijkl","version":null,"script":null}"#,
            r#"{"projectId":"prj_abcdefghijkl"}"#,
            r#"{"projectId":"prj_abcdefghijkl","version":2,"script":"  \n"}"#,
        ] {
            let file = cloud_file(&format!(r#"{{"machineId":"m1","project":{project}}}"#));
            assert_eq!(file.setup_script(), None, "{project}");
        }
        // A machine from a repository alone, as before projects.
        assert_eq!(cloud_file(r#"{"machineId":"m1"}"#).setup_script(), None);
    }

    #[test]
    fn a_setup_check_runs_the_script_it_checks() {
        let check = cloud_file(r#"{"machineId":"m1","check":{"projectId":"prj_1","version":3,"script":"make deps"}}"#);
        assert_eq!(check.setup_script(), Some("make deps".into()));
        // A check of the repository's own setup runs it, whatever else the file names.
        let own = cloud_file(
            r#"{"machineId":"m1","check":{"projectId":"prj_1","version":null,"script":null},
                "project":{"projectId":"prj_1","version":3,"script":"make deps"}}"#,
        );
        assert_eq!(own.setup_script(), None);
    }

    #[test]
    fn a_cloud_file_needs_a_machine() {
        let dir = std::env::temp_dir().join(format!("nh-cloudfile-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("cloud.json");
        assert_eq!(CloudFile::load(&path), None);
        std::fs::write(&path, r#"{"machineId":"m1","gatewayUrl":"https://gw"}"#).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            CloudFile::load(&path),
            Some(CloudFile {
                machine_id: "m1".into(),
                gateway_url: Some("https://gw".into()),
                setup: None,
                held_setup: None,
                check: None,
                project: None,
                push: None,
            })
        );
        // A setup check's machine also names the project, the version and its script.
        std::fs::write(
            &path,
            r#"{"machineId":"m1","check":{"projectId":"prj_1","version":3,"script":"make deps"}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            CloudFile::load(&path).and_then(|file| file.check),
            Some(crate::setup_check::CheckFile {
                project_id: "prj_1".into(),
                version: Some(3),
                script: Some("make deps".into()),
            })
        );
        // A machine Gateway sets up itself names its repository and the grant for its token.
        std::fs::write(
            &path,
            r#"{"machineId":"m1","setup":{"repo":"acme/web","grant":"sealed"}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let setup = CloudFile::load(&path).and_then(|file| file.setup);
        assert_eq!(setup.as_ref().map(|s| s.repo.as_str()), Some("acme/web"));
        assert!(!format!("{setup:?}").contains("sealed"));
        std::fs::write(&path, r#"{"machineId":""}"#).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(CloudFile::load(&path), None);
        // A machine for a session that may push has a sealed push grant.
        std::fs::write(&path, r#"{"machineId":"m1","push":{"grant":"sealed"}}"#).unwrap_or_else(|e| panic!("{e}"));
        let push = CloudFile::load(&path).and_then(|file| file.push).map(|push| push.grant);
        assert_eq!(push.as_deref(), Some("sealed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn names(setup: &SetupFile) -> Option<Vec<(String, String)>> {
        setup
            .repositories()
            .map(|repos| repos.into_iter().map(|entry| (entry.repo, entry.grant)).collect())
    }

    #[test]
    fn a_single_repository_setup_still_reads() {
        let file: CloudFile = serde_json::from_str(r#"{"machineId":"m1","setup":{"repo":"acme/web","grant":"g-web"}}"#)
            .unwrap_or_else(|e| panic!("{e}"));
        let setup = file.setup.unwrap_or_else(|| panic!("no setup"));
        assert_eq!(names(&setup), Some(vec![("acme/web".into(), "g-web".into())]));
    }

    #[test]
    fn a_project_setup_lists_its_repositories_primary_first() {
        let file: CloudFile = serde_json::from_str(
            r#"{"machineId":"m1","setup":{"repo":"acme/web","grant":"g-web","repos":[
                {"repo":"acme/web","grant":"g-web"},
                {"repo":"acme/api","grant":"g-api"},
                {"repo":"acme/../x","grant":"g-bad"},
                {"repo":"ACME/api","grant":"g-again"}
            ]}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let setup = file.setup.unwrap_or_else(|| panic!("no setup"));
        assert_eq!(
            names(&setup),
            Some(vec![
                ("acme/web".into(), "g-web".into()),
                ("acme/api".into(), "g-api".into()),
            ])
        );
        assert!(!format!("{setup:?}").contains("g-"));
        let bad_primary: SetupFile =
            serde_json::from_str(r#"{"repo":"acme/web","grant":"g","repos":[{"repo":"..","grant":"g"}]}"#)
                .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(bad_primary.repositories(), None);
    }

    /// Each repository's base branch and folder, and the primary's branch alone; an older Gateway's file gives the
    /// default checkout (the repository's name, its default branch).
    #[test]
    fn each_repository_carries_its_base_branch_and_folder() {
        let checkouts = |text: &str| -> Vec<(String, Checkout)> {
            let setup: SetupFile = serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}"));
            setup
                .repositories()
                .unwrap_or_default()
                .into_iter()
                .map(|entry| (entry.repo.clone(), entry.checkout()))
                .collect()
        };
        let at = |folder: Option<&str>, branch: Option<&str>| Checkout {
            folder: folder.map(String::from),
            branch: branch.map(String::from),
        };
        assert_eq!(
            checkouts(
                r#"{"repo":"acme/web","grant":"g","branch":"develop","repos":[
                    {"repo":"acme/web","grant":"g","branch":"develop","folder":"acme-web"},
                    {"repo":"other/web","grant":"g","branch":null,"folder":"other-web"}
                ]}"#
            ),
            [
                ("acme/web".to_string(), at(Some("acme-web"), Some("develop"))),
                ("other/web".to_string(), at(Some("other-web"), None)),
            ]
        );
        assert_eq!(
            checkouts(r#"{"repo":"acme/web","grant":"g","branch":"develop"}"#),
            [("acme/web".to_string(), at(None, Some("develop")))]
        );
        assert_eq!(
            checkouts(r#"{"repo":"acme/web","grant":"g","repos":[{"repo":"acme/web","grant":"g"}]}"#),
            [("acme/web".to_string(), Checkout::default())]
        );
    }
}
