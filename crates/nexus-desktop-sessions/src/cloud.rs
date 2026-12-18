//! Cloud machines: one Linux VM per Code session, which Nexus Gateway starts at its
//! provider. This build runs them through `nexus_cloud::desktop`: Gateway's list and sessions,
//! wake, sleep and delete, the relay to each one's host, the setup on every connect, and the Claude and GitHub
//! sign-ins it gets from this computer. Here: [`GpuiEnv`], what the cloud machines need from this build (the Nexus
//! app's settings.json and keychain, the sign-in, and `machines.rs` for their relays and events), and the end of a
//! cloud session ([`end_session`], `endCloudSessions`). A new cloud session goes through Gateway's sessions
//! (`project_start.rs`, `startCloudSession`). The words the screens show are the Nexus app's (`words`, from its
//! `cloud-state.ts`).
//!
//! The cloud machines run only while this build owns the store ([`start`]): they write
//! settings.json. While the Nexus app runs, it runs them, and they are listed here as it saved them.

pub mod codex_sign_in;
mod first_message;
pub mod project_start;
pub mod setup_line;
pub mod waiting;
pub mod words;

mod start_signal;
mod start_steps;

pub use start_signal::StartClock;
pub use start_steps::{Shown as StartShown, waiting_words};

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use nexus_client::Client;
use nexus_cloud::link::WAKE_DEADLINE;
use nexus_desktop_core::secrets::Vault;
use nexus_desktop_core::settings::Settings;
use nexus_remote::install::{Fetch, Source};
use nexus_remote::machine::{Sink, Status};
use serde_json::{Value, json};

pub use nexus_cloud::desktop::{
    Cloud, CloudAccount, CloudClaudeAccount, CloudEnv, CloudInfo, CloudPort, CloudProgress, CloudRepo, CloudState,
    CloudStep, GITHUB_NOT_CONNECTED, Options, RECONNECTING, WAKING,
};

use crate::code_run::NewSession;
use crate::machines::Machines;
use waiting::{Message, Waiting};

/// How often a session's start looks at its machine while it comes up.
const LOOK: Duration = Duration::from_millis(200);

/// How long a start waits in each step after Gateway's queue: for its machine to boot, then for Nexus to connect to it.
/// It is the machine's own wait ([`WAKE_DEADLINE`]), which the bring-up and the connect use, and a little more. So the
/// machine gives up first and says why, and a start that failed here never comes up afterwards.
const STUCK: Duration = Duration::from_secs(WAKE_DEADLINE.as_secs() + 30);

/// The machine's own wait in whole minutes, as the start's failure names it.
const STUCK_MINUTES: u64 = WAKE_DEADLINE.as_secs() / 60;

/// Where a start is after Gateway made its machine: each step but the queue has [`STUCK`] to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Gateway has no room yet. The queue has no limit: the session shows the wait.
    Queued,
    /// The machine is being made or woken.
    Booting,
    /// The machine runs, and Nexus connects to it and reads its host.
    Connecting,
}

/// Why a start failed after [`STUCK`] in `step`.
fn stuck_error(step: Step) -> String {
    match step {
        Step::Connecting => {
            format!("The machine started, but Nexus did not connect to it within {STUCK_MINUTES} minutes.")
        }
        Step::Queued | Step::Booting => format!("The machine did not start within {STUCK_MINUTES} minutes."),
    }
}

/// Why a start stops after the person ended its session.
const ENDED: &str = "The session was ended.";

/// What the cloud machines need from this build: the Nexus app's settings.json (written only while this build owns
/// the store) and keychain, the Gateway sign-in, and `machines.rs`, where their relays' events and their own go.
pub struct GpuiEnv {
    machines: Arc<Machines>,
    client: Mutex<Option<Client>>,
}

impl GpuiEnv {
    fn new(machines: Arc<Machines>, client: Client) -> GpuiEnv {
        GpuiEnv {
            machines,
            client: Mutex::new(Some(client)),
        }
    }
}

impl CloudEnv for GpuiEnv {
    fn settings(&self) -> Settings {
        crate::desktop_settings::load()
    }

    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        crate::desktop_settings::update(|settings| {
            change(settings);
            Ok(())
        })
        .map(drop)
    }

    fn vault(&self) -> Vault {
        crate::keychain::vault()
    }

    fn gateway(&self) -> Option<Client> {
        self.client.lock().ok()?.clone()
    }

    fn emit(&self, event: &str, payload: Value) {
        self.machines.cloud_event(event, &payload, &self.settings());
    }

    fn sink(&self, machine: &str) -> Arc<dyn Sink> {
        self.machines.sink(machine)
    }

    fn source(&self) -> Source {
        crate::machines::host_source()
    }

    fn fetch(&self) -> Option<Fetch> {
        Some(crate::machines::host_fetch())
    }

    /// The Nexus app's data folder, so either app reaches a machine with the key the other made.
    fn data_dir(&self) -> PathBuf {
        crate::paths::data_dir().unwrap_or_else(|| std::env::temp_dir().join("nexus-desktop"))
    }
}

static RUNNING: OnceLock<(Cloud, Arc<GpuiEnv>)> = OnceLock::new();

/// Run the cloud machines here, once this build owns the store: their saved relays start (a sleeping one stays
/// asleep), and Gateway's list is asked for now and every 30 seconds. Once for the app's life.
pub fn start(client: Client) {
    if RUNNING.get().is_some() {
        return;
    }
    let machines = crate::machines::get();
    let env = Arc::new(GpuiEnv::new(machines.clone(), client));
    let runtime = crate::code_run::runtime();
    let _inside = runtime.enter();
    let cloud = Cloud::new(env.clone(), Options::default());
    if RUNNING.set((cloud.clone(), env)).is_ok() {
        machines.set_cloud(cloud.clone());
        cloud.start();
    }
}

/// The cloud machines, while they run here.
pub fn get() -> Option<Cloud> {
    RUNNING.get().map(|(cloud, _)| cloud.clone())
}

/// The sign-in changed (signed in or out, another organization or Gateway): the previous one's cloud machines end
/// here before this returns, and the new one's are asked for.
pub fn session_changed(client: Option<Client>) {
    if let Some((cloud, env)) = RUNNING.get() {
        if let Ok(mut current) = env.client.lock() {
            *current = client;
        }
        cloud.session_changed();
    }
}

/// A new cloud session (`startCloudSession`): its first message and choices, the repository it starts from, and the
/// request id its start is named from, the same on a retry. `waiting` holds the messages sent after the first while the
/// session starts; a start shares them.
#[derive(Debug, Clone)]
pub struct CloudStart {
    pub request_id: String,
    /// The repository the person picked; empty for a start with no repository, which is an empty workspace.
    pub repo: String,
    pub new: NewSession,
    pub waiting: Waiting,
    /// What Gateway starts (`project_start.rs`): a Gateway project, the picked repository, or an empty workspace, on a
    /// machine of its own.
    pub run: project_start::ProjectRun,
    /// The read-only copy of this computer's notes that the session gets ([`send_memory`]), read as the start begins
    /// (`workspace/cloud_memory.rs`). None: no note goes, as while shared memory or the project's Memory is off, and an
    /// empty copy clears what an earlier attempt left on the machine.
    pub memory: Option<nexus_agent_memory::CloudNotes>,
    /// The saved Claude account its machine runs on; None: the one every machine gets.
    pub account: Option<String>,
}

impl CloudStart {
    /// The repository the session starts from, if it has one.
    pub fn repo_url(&self) -> Option<&str> {
        Some(self.repo.as_str()).filter(|repo| !repo.trim().is_empty())
    }

    /// The session on its machine, once the host started it.
    pub fn thread(&self) -> Option<String> {
        self.run.thread()
    }

    /// The `sessionId` its machine carries at Gateway (`cs_…`), once Gateway answered.
    pub fn machine_session(&self) -> Option<String> {
        self.run.session()
    }

    /// The session End names for this start: the session on its machine once the host made one, else Gateway's session
    /// for it, else the draft it shows under until Gateway answers.
    pub fn end_id(&self, draft: &str) -> String {
        self.thread()
            .or_else(|| self.machine_session())
            .unwrap_or_else(|| draft.to_string())
    }

    /// Whether session `session` names this start: the session on its machine, Gateway's session for it, or the
    /// request it was made from.
    pub fn is_session(&self, session: &str) -> bool {
        self.thread().is_some_and(|thread| thread == session)
            || self.machine_session().is_some_and(|machine| machine == session)
            || self.request_id == session
    }
}

/// `owner/name` for a GitHub URL or a short name, as Gateway names a repository. None when the text names none.
fn repo_name(text: &str) -> Option<String> {
    let text = text.trim();
    let text = ["https://github.com/", "http://github.com/", "git@github.com:"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    let text = text.trim_end_matches('/');
    let text = text.strip_suffix(".git").unwrap_or(text);
    let (owner, name) = text.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/')).then_some(format!("{owner}/{name}"))
}

/// The run a start from repository `repo` waits on: that repository, else an empty workspace when none was picked.
/// Gateway names a repository `owner/name` and normalizes a URL; a text that names no repository goes as it is, so
/// Gateway refuses it rather than starting an empty workspace in its place.
pub fn run_of(repo: &str) -> project_start::ProjectRun {
    match repo.trim() {
        "" => project_start::ProjectRun::plain(),
        repo => project_start::ProjectRun::repo(repo_name(repo).unwrap_or_else(|| repo.to_string())),
    }
}

/// Sends the messages that waited for session `id`, in order, each answered before the next: the host puts each into
/// the running turn at the agent's next step. A failed one goes back first, and the start fails with why; Try again
/// sends it then.
/// A failed message goes back unless it may have reached a host that does not keep message ids
/// ([`crate::send_once`]): sending it again there could tell the agent twice, so the error says to check the session.
async fn send_waiting(machines: &Machines, machine: &str, id: &str, waiting: &Waiting) -> Result<(), String> {
    send_each(
        waiting,
        |message| async move { send(machines, machine, id, &message).await },
    )
    .await
}

/// How often a send waiting on a message being rewritten in the composer looks again (`waiting::Hold`).
const HELD_LOOK: std::time::Duration = std::time::Duration::from_millis(250);

/// `send_waiting`'s rule, with the one send given: each message in order, each answered before the next. A failed
/// one goes back first, unless sending it again could tell the agent twice ([`crate::send_once::Failed::may_send_again`]).
/// A message being rewritten waits, with those after it, until the rewrite ends.
async fn send_each<F, Fut>(waiting: &Waiting, mut send: F) -> Result<(), String>
where
    F: FnMut(Message) -> Fut,
    Fut: Future<Output = Result<(), crate::send_once::Failed>>,
{
    loop {
        let Some(message) = waiting.next() else {
            if waiting.holds() {
                tokio::time::sleep(HELD_LOOK).await;
                continue;
            }
            return Ok(());
        };
        if let Err(failed) = send(message.clone()).await {
            if failed.may_send_again() {
                waiting.put_back(message);
            } else {
                waiting.answered();
            }
            return Err(failed.say());
        }
        waiting.answered();
    }
}

/// One message to session `id`, with its files (`wb_send`, or `wb_send_files` when it has some), named by its
/// `send_id`. A lost answer goes again to a host that keeps ids ([`crate::send_once::send`]).
async fn send(machines: &Machines, machine: &str, id: &str, message: &Message) -> Result<(), crate::send_once::Failed> {
    let files = machines
        .upload(machine, id, &message.attachments)
        .await
        .map_err(crate::send_once::Failed::not_sent)?;
    let images = crate::attachments::session_images(&message.attachments);
    let call = if files.is_empty() { "wb_send" } else { "wb_send_files" };
    let mut args = json!({ "threadId": id, "text": message.text, "images": images, "files": files });
    if !message.send_id.is_empty() {
        args["messageId"] = Value::from(message.send_id.as_str());
    }
    // Only when set, as `Runs::send`: an older host ignores it, and the message joins the turn.
    if message.queued {
        args["queued"] = Value::Bool(true);
    }
    let keeps_ids = machines.offers(machine, nexus_workbench::send_once::FEATURE);
    crate::send_once::send(keeps_ids, &crate::send_once::RETRY_AFTER, || {
        crate::machines::answer(machines.call_typed(machine, call, args.clone()))
    })
    .await
    .map(drop)
}

/// Sends `start`'s machine the read-only copy of this computer's notes (`host_memory`), once it is connected and before
/// the session takes its first message. It goes through Gateway's relay as the connect's `host_provision` does, not as
/// a `wb_*` call ([`Machines::call`] takes only those), so only a cloud machine gets it. A machine that can't keep it
/// (an older host) leaves the session without notes, and the start goes on.
///
/// A start with no copy sends an empty one. A retry runs on the same machine, and an earlier attempt may have left its
/// copy there: the host removes the store for an empty copy, so the notes do not outlive the setting that sent them.
async fn send_memory(cloud: &Cloud, machine: &str, start: &CloudStart) {
    let empty = nexus_agent_memory::CloudNotes::default();
    let copy = start.memory.as_ref().unwrap_or(&empty);
    if let Err(error) = cloud
        .call(machine, nexus_workbench::provision::MEMORY_CALL, json!(copy))
        .await
    {
        eprintln!("nexus-desktop: the cloud session's notes did not reach its machine: {error}");
    }
}

/// The clock of a start that may get stuck: it runs from when the machine left Gateway's queue (a queued machine
/// waits as long as Nexus has no room), starts over at each new step, and starts over when it is queued again.
#[derive(Debug, Default)]
struct Deadline {
    /// The step the start is in, and since when.
    since: Option<(Step, Instant)>,
}

impl Deadline {
    /// Whether the start spent `limit` in `step` at `now`. The queue has no limit, and each other step starts its own
    /// clock: a machine that took most of its time to boot still gets all of it to connect.
    fn passed(&mut self, step: Step, now: Instant, limit: Duration) -> bool {
        if step == Step::Queued {
            self.since = None;
            return false;
        }
        let since = match self.since {
            Some((at, since)) if at == step => since,
            _ => {
                self.since = Some((step, now));
                now
            }
        };
        now.duration_since(since) >= limit
    }
}

/// Resolves once cloud machine `id` runs and its host was read; fails when it fails or goes (`machineRunning`), when
/// it does not boot or connect within [`STUCK`] of each step's start, or when the session was ended. `retried` is the failed step a
/// retry started from: it stays the machine's last step until the next one.
async fn running(
    machines: &Machines,
    id: &str,
    retried: Option<CloudProgress>,
    waiting: &Waiting,
) -> Result<(), String> {
    let mut stale = retried;
    let mut deadline = Deadline::default();
    loop {
        if waiting.ended() {
            return Err(ENDED.into());
        }
        let machine = machines.cloud().into_iter().find(|machine| machine.id == id);
        // Once another step shows, the retry is on its way: a failure from then on counts, the same one too.
        if machine.as_ref().is_some_and(|machine| machine.progress != stale) {
            stale = None;
        }
        let failure = match &machine {
            None => Some("The machine for this session was deleted.".to_string()),
            Some(machine) if machine.info.state == CloudState::Gone => {
                Some("The machine for this session was deleted.".to_string())
            }
            Some(machine) if machine.info.state == CloudState::Failed => Some(
                machine
                    .info
                    .error
                    .clone()
                    .unwrap_or_else(|| "The machine for this session broke.".into()),
            ),
            Some(machine) => machine
                .progress
                .as_ref()
                .filter(|step| Some(*step) != stale.as_ref())
                .and_then(|step| step.error.clone()),
        };
        if let Some(failure) = failure {
            return Err(failure);
        }
        let step = match machine.as_ref().map(|machine| machine.info.state) {
            Some(CloudState::Queued) => Step::Queued,
            Some(CloudState::Ready) => Step::Connecting,
            _ => Step::Booting,
        };
        if machine.is_some_and(|machine| matches!(machine.status, Status::Connected { .. }) && machine.read) {
            return Ok(());
        }
        if deadline.passed(step, Instant::now(), STUCK) {
            return Err(stuck_error(step));
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// How ending a cloud session went (`endCloudSessions`): its machine is deleted, or it holds commits that are on no
/// remote and waits for the person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    Gone,
    /// The worktrees holding commits on no remote: nothing was deleted.
    Unpushed(Vec<String>),
}

/// Ends a cloud session (archive or delete) by deleting its machine: unless `force`,
/// a machine holding commits that are on no remote stays. A deleted one leaves this computer's list at once. Its
/// machine is gone before it could say that the session was archived, so an archive runs the person's hooks here.
pub async fn end_session(
    machines: &Machines,
    cloud: &Cloud,
    machine: &str,
    end: words::End,
    force: bool,
) -> Result<Ended, String> {
    let archived = match end {
        words::End::Archive => machines.archive_told(machine),
        words::End::Delete => None,
    };
    // A session Gateway started from a project (`cs_…`) ends there too, so it is not left starting.
    let project_session = machines
        .cloud()
        .into_iter()
        .find(|view| view.id == machine)
        .and_then(|view| view.info.session_id)
        .filter(|session| session.starts_with("cs_"));
    let unpushed = cloud.delete(machine, force).await?;
    if !unpushed.is_empty() {
        return Ok(Ended::Unpushed(unpushed));
    }
    if let Some(session) = project_session
        && let Err(error) = cloud.stop_gateway_session(&session).await
    {
        eprintln!("nexus-desktop-gpui: cloud: stop {session}: {error}");
    }
    machines.forget(machine);
    machines.run_hooks(archived);
    Ok(Ended::Gone)
}

#[cfg(test)]
mod tests;
