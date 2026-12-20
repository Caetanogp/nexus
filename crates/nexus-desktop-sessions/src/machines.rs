//! Servers: Code sessions on a person's own Linux servers over SSH. Each server in the Nexus app's `settings.json`
//! (`machines` of kind `ssh`) gets one connection while the app runs: nexus-remote's [`Remote`] over its [`SshLink`].
//! The link installs or updates the Nexus host there (the desktop app's own version, `NEXUS_HOST_VERSION`, from the
//! downloads host or a local `NEXUS_HOST_BINARY`), starts it, reads its token and says hello. The relay checks the
//! host's protocol and version, waits for Retry after disconnection, and catches every followed session up from its
//! event log.
//!
//! A server answers the same `wb_*` calls as this computer's workbench and pushes the same `wb:*` events. [`Machines`]
//! keeps what the windows show of each: its projects and sessions (`wb_overview`, then `wb:projects` and `wb:thread`)
//! and the events of each session a window opened (`wb_thread_page`, then `wb:event`). A window reads them as it reads
//! the store (`code.rs`), and sends its commands with [`Machines::call`]. Moments that need the person notify as this
//! computer's do (`notify.rs`), and run the person's hooks here (`machines/hooks.rs`).
//!
//! Cloud machines (kind `cloud`) are one more machine here: their sessions, calls and events go
//! the same way, but their relay is the cloud machines' (`cloud.rs`, `nexus_cloud::desktop`), which wake them for a
//! call the person makes, set them up and follow Gateway's list. Until it runs (this build does not own the store),
//! a cloud machine is listed as the Nexus app saved it, and its calls say so ([`NOT_HERE`]).

use nexus_task::SpawnBoxed;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
pub use nexus_desktop_core::machine_label::{CLOUD, Room, machine_label};
use nexus_desktop_core::notify::AgentNames;
use nexus_desktop_core::servers::ServerCheck;
use nexus_desktop_core::settings::{MachineSetting, Settings};
pub use nexus_remote::CallError;
use nexus_remote::client::Pushed;
use nexus_remote::install::{Installer, Source};
use nexus_remote::login::Logins;
use nexus_remote::machine::{Backoff, Link, Remote, Sink, SshLink, Status, relayable};
use nexus_remote::ssh::{Target, valid_destination};
use nexus_workbench::event::{Delta, Project, StoredEvent, ThreadStatus, ThreadSummary, WbEvent};
use serde_json::{Value, json};

use crate::cloud::{Cloud, CloudInfo, CloudProgress};

mod cloud_memory;
mod hooks;
mod machine_browser;
mod server_tools;
pub use hooks::{MachineHooks, Told};
pub use machine_browser::machine_tabs;
pub use server_tools::ServerTools;
mod subsession_settings;

#[cfg(test)]
use crate::code::Block;
use crate::code::{self, CodeProject, CodeSession, Transcript};

/// The Nexus host this build installs: the desktop app's version (`build.rs`).
pub const HOST_VERSION: &str = env!("NEXUS_HOST_VERSION");

/// Where this build's host comes from, checked with the updater's key this build carries (`None` in a keyless build,
/// which skips the signature, and installs the static `nexus-host` beside its executable when it has one:
/// `nexus_remote::install::own_host`).
pub fn host_source() -> Source {
    Source::app(HOST_VERSION, crate::updates::verification_key())
}

/// A server's connection or what it holds changed: read [`Machines`] again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub machine: String,
    /// Only a session's streamed answer moved (`stream.rs`): the open view draws again, nothing is read.
    pub streamed: bool,
}

/// A server for the sidebar and Settings › Servers.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub ssh: String,
    pub status: Status,
    /// Sessions working or waiting there: "Update now" stops them.
    pub busy: usize,
}

/// A cloud machine for the sidebar, Settings › Cloud and its session's page: its provider state as Gateway last
/// said ([`CloudInfo`]), where its relay is, and the last step of its create or wake.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudView {
    pub id: String,
    pub info: CloudInfo,
    pub status: Status,
    /// The latest step while it is created or woken, or the one that failed (`cloud_progress`).
    pub progress: Option<CloudProgress>,
    /// Its projects and sessions were read once it connected.
    pub read: bool,
}

impl CloudView {
    /// What the app calls this machine: never its session's title ([`machine_label`](nexus_desktop_core::machine_label)).
    pub fn label(&self, room: Room) -> String {
        self.info.label(room)
    }

    /// Whether `session` is this cloud machine's: Gateway's session id (`cs_…`) it carries, or the session on the
    /// machine (`t_…`) once its start learned it. The second is what finds the machine while it sleeps, before its
    /// threads are read.
    pub fn holds_session(&self, session: &str) -> bool {
        self.info.session_id.as_deref() == Some(session) || self.info.thread_id.as_deref() == Some(session)
    }
}

/// What a cloud machine's call answers while this build does not run the cloud machines.
pub const NOT_HERE: &str =
    "Cloud sessions run in the Nexus app while it is open. Quit it, or take over from Code, to run them here.";

/// Why a call to a cloud machine waits: the app has no connection to it yet.
fn not_connected_yet() -> String {
    nexus_desktop_ui::i18n::tr("Not connected to this machine yet.").into()
}

/// A call whose answer never came back to this app: the link dropped. It names the machine, not the server.
const ANSWER_LOST: &str = "The machine's answer was lost.";

/// The answer of a [`Machines::call_typed`]. A call whose task ended with no answer may have been done:
/// [`CallError::MaybeApplied`].
pub async fn answer(answered: oneshot::Receiver<Result<Value, CallError>>) -> Result<Value, CallError> {
    answered
        .await
        .unwrap_or_else(|_| Err(CallError::MaybeApplied(ANSWER_LOST.into())))
}

/// An upload's answer this app could not read.
pub const UPLOAD_UNREAD: &str =
    "The machine answered the upload in a form this app can't read. Update Nexus and try again.";

/// How a server's connection is made: over SSH in the app, a stand-in in the tests.
pub type Links = Arc<dyn Fn(&MachineSetting) -> Arc<dyn Link> + Send + Sync>;

/// The servers, their connections and what the windows read of them.
pub struct Machines {
    state: Mutex<State>,
    result_revisions: crate::result_revisions::Revisions,
    listeners: Mutex<Vec<UnboundedSender<Changed>>>,
    logins: Logins,
    links: Links,
    backoff: Backoff,
    runtime: tokio::runtime::Handle,
    /// The Gateway the app is signed in to: a server's sign-in goes to it.
    gateway: Mutex<String>,
    /// The cloud machines' relays, once they run here (`cloud.rs`).
    cloud: Mutex<Option<Cloud>>,
    /// The GitHub sign-in running on each cloud machine (`cloud:github`), its latest word.
    github: Mutex<HashMap<String, Value>>,
    /// Codex's sign-in on each cloud machine (`cloud:codex`), its latest word: a new session's start card reads it.
    codex: Mutex<HashMap<String, Value>>,
    /// The server a chat asked to sign in to Nexus (its error's button): Settings › Remote servers starts it.
    sign_in_asked: Mutex<Option<String>>,
    /// Each server's dev-server forwards, for its sessions' Browser (`machines/previews.rs`). Apart from the state's
    /// lock: a relay's status closes them while it holds its own.
    previews: Mutex<HashMap<String, Arc<nexus_remote::forward::Forwards>>>,
    /// What answers the servers' agents' calls of the app's tools (`server_tools.rs`).
    server_tools: server_tools::ServerToolsCell,
    /// Settings' subsession settings as last handed to the machines (`machines/subsession_settings.rs`).
    subsessions: Mutex<Option<Value>>,
    /// The features each host named at its last connect, for a sleeping cloud machine's controls (`features.rs`).
    known_features: features::KnownFeatures,
    /// What runs the person's hooks for the machines' sessions (`machines/hooks.rs`); unset: none runs.
    hooks: OnceLock<Arc<MachineHooks>>,
    me: Weak<Machines>,
}

#[derive(Default)]
struct State {
    /// The servers and the cloud machines, in the order they were saved.
    servers: Vec<Server>,
}

/// How a machine is reached.
enum Reach {
    /// A server, over its own SSH relay.
    Ssh(Remote),
    /// A cloud machine, through the cloud machines (`Cloud`), which hold its relay.
    Cloud,
}

/// Where a machine's calls go, taken out of the state's lock.
enum Caller {
    Remote(Remote),
    Cloud(Cloud, String),
    /// A cloud machine while the cloud machines do not run here.
    Away,
}

impl Caller {
    async fn call(&self, call: &str, args: Value) -> Result<Value, CallError> {
        match self {
            Caller::Remote(remote) => remote.call(call, args).await,
            Caller::Cloud(cloud, id) => cloud.call(id, call, args).await,
            Caller::Away => Err(CallError::NotSent(NOT_HERE.into())),
        }
    }

    async fn call_with_remote(&self, call: &str, args: Value) -> Result<(Remote, Value), CallError> {
        match self {
            Caller::Remote(remote) => remote.call(call, args).await.map(|answer| (remote.clone(), answer)),
            Caller::Cloud(cloud, id) => cloud.call_with_remote(id, call, args).await,
            Caller::Away => Err(CallError::NotSent(NOT_HERE.into())),
        }
    }
}

struct Server {
    setting: MachineSetting,
    reach: Reach,
    /// Its projects and sessions were read once connected (and again at each connect).
    read: bool,
    projects: Vec<Project>,
    threads: HashMap<String, ThreadSummary>,
    /// The sessions a window opened, by id.
    followed: HashMap<String, Followed>,
    /// What changed while the connect's `wb_overview` read was on its way. It is newer than that read, so the read
    /// leaves it as it is.
    since_read: Option<SinceRead>,
}

/// The projects and sessions that a call's answer or a push changed after `wb_overview` was asked for.
#[derive(Default)]
struct SinceRead {
    /// A `wb:projects` push came: the host's whole list, newer than the read's.
    projects_pushed: bool,
    projects: HashSet<String>,
    threads: HashSet<String>,
    /// Events for the hooks whose session the read brings.
    waiting: Vec<nexus_workbench::hooks::Fire>,
}

impl Server {
    /// Keep the connect's read of the projects and sessions, under what changed since it was asked for.
    /// Answers what the hooks are told of it.
    fn read_overview(&mut self, projects: Vec<Project>, threads: Vec<ThreadSummary>) -> Vec<Told> {
        let since = self.since_read.take().unwrap_or_default();
        if !since.projects_pushed {
            let mut read = projects;
            for id in &since.projects {
                read.retain(|project| project.id != *id);
                read.extend(self.projects.iter().find(|project| project.id == *id).cloned());
            }
            self.projects = read;
        }
        let mut read: HashMap<String, ThreadSummary> =
            threads.into_iter().map(|thread| (thread.id.clone(), thread)).collect();
        for id in &since.threads {
            read.remove(id);
            if let Some(thread) = self.threads.get(id) {
                read.insert(id.clone(), thread.clone());
            }
        }
        let mut told: Vec<Told> = read
            .values()
            .flat_map(|thread| self.told_changed(thread, false))
            .collect();
        self.threads = read;
        self.read = true;
        told.extend(self.told_waiting(since.waiting));
        told
    }
}

#[derive(Default)]
struct Followed {
    /// By event number: a page from the machine, one from Gateway and a pushed event are one log, so the second copy
    /// of a number replaces the first.
    events: BTreeMap<i64, (i64, WbEvent)>,
    /// What Gateway's history held for it (a cloud machine's session, `history.rs`); None until asked, and on a server.
    history: Option<HistoryRead>,
    /// Try again invalidates failures from the previous Gateway read's machine fallback.
    history_attempt: u64,
    /// The first page arrived.
    loaded: bool,
    /// Reading it failed; read again once the server is connected again.
    error: Option<String>,
    /// A read is on its way.
    loading: bool,
    /// Older events exist before the first one held.
    more: bool,
    /// A read of the page before the first event held is on its way.
    loading_older: bool,
    /// The last event number Gateway's latest page held (0: none).
    gateway_last: i64,
    /// Events between Gateway's last and the first one held are missing: older pages come from the machine until
    /// they meet Gateway's.
    gap: bool,
    /// The slash commands the agent last reported before the machine's latest page (its `carried`), by event number.
    carried_commands: Option<(i64, Vec<String>)>,
}

impl Followed {
    /// The agent's slash commands as it last reported them: in an event held or carried past the latest page.
    fn commands(&self) -> Option<Vec<String>> {
        let held = self.events.iter().rev().find_map(|(seq, (_, event))| match event {
            WbEvent::Commands { commands } => Some((*seq, commands)),
            _ => None,
        });
        let carried = self.carried_commands.as_ref().map(|(seq, commands)| (*seq, commands));
        held.into_iter()
            .chain(carried)
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, commands)| commands.clone())
    }
}

/// The app's servers, for every window.
pub fn get() -> Arc<Machines> {
    static MACHINES: OnceLock<Arc<Machines>> = OnceLock::new();
    MACHINES
        .get_or_init(|| {
            let links: Links = Arc::new(|machine: &MachineSetting| {
                Arc::new(SshLink {
                    installer: installer(&machine.ssh),
                }) as Arc<dyn Link>
            });
            let machines = Machines::new(links, Backoff::default(), crate::code_run::runtime());
            #[cfg(not(any(test, feature = "test-support")))]
            if let Some(hooks) = MachineHooks::of_this_app() {
                machines.set_hooks(hooks);
            }
            machines
        })
        .clone()
}

/// How to reach `ssh` outside the connection (a check, a sign-in), and to install the host there.
fn installer(ssh: &str) -> Installer {
    Installer {
        target: Target::Ssh {
            destination: ssh.to_string(),
        },
        source: host_source(),
        fetch: Some(host_fetch()),
    }
}

/// The host's downloads, with the sign-in now: a server's and a cloud machine's.
pub fn host_fetch() -> nexus_remote::install::Fetch {
    nexus_desktop_updates::host_download::host_fetch()
}

/// Where a relay's events go: back into [`Machines`], tagged with the server.
struct MachineSink {
    machines: Weak<Machines>,
    machine: String,
    /// Sub-agents' names, so a notification says which one asks.
    agents: AgentNames,
    replies: Arc<reply_recovery::ReplyRecovery>,
}

mod reply_recovery;

impl Sink for MachineSink {
    fn push(&self, push: &Pushed) {
        if machine_browser::heard(&self.machine, push) {
            return;
        }
        if let Some(machines) = self.machines.upgrade()
            && !machines.app_tool(&self.machine, push)
        {
            machines.heard(&self.machine, push, &self.agents, &self.replies);
        }
    }

    fn retire_draft(&self, thread: &str, target: nexus_workbench::draft_boundary::DraftTarget<'_>) {
        if let Some(machines) = self.machines.upgrade()
            && self.replies.retire_draft(thread, target)
        {
            machines.tell(&self.machine, true);
        }
    }

    fn status(&self, status: &Status) {
        if let Some(machines) = self.machines.upgrade() {
            // No lock of the state here: the relay may hold its own while it says its status.
            match status {
                Status::Connected { host, .. } => {
                    let replies = self.replies.connected();
                    machines.known_features.keep(&self.machine, &host.features);
                    machines.connected(&self.machine, replies);
                }
                Status::Connecting { .. }
                | Status::NeedsUpdate { .. }
                | Status::Updating
                | Status::Unreachable { .. }
                | Status::Closed => {
                    machines.result_revisions.disconnected(&self.machine);
                    self.replies.disconnected();
                }
            }
            if matches!(status, Status::Unreachable { .. } | Status::Closed) {
                machines.close_previews(Some(&self.machine));
            }
            machines.changed(&self.machine);
        }
    }

    fn caught_up(&self, remote: &Remote) {
        if let Some(machines) = self.machines.upgrade() {
            self.replies.refresh(remote.clone(), &machines.runtime);
        }
    }
}

impl Machines {
    pub fn new(links: Links, backoff: Backoff, runtime: tokio::runtime::Handle) -> Arc<Machines> {
        Arc::new_cyclic(|me| Machines {
            state: Mutex::new(State::default()),
            result_revisions: Default::default(),
            listeners: Mutex::new(Vec::new()),
            logins: Logins::default(),
            links,
            backoff,
            runtime,
            gateway: Mutex::new(String::new()),
            cloud: Mutex::new(None),
            github: Mutex::new(HashMap::new()),
            codex: Mutex::new(HashMap::new()),
            sign_in_asked: Mutex::new(None),
            previews: Mutex::new(HashMap::new()),
            server_tools: Mutex::default(),
            subsessions: Mutex::new(None),
            known_features: Default::default(),
            hooks: OnceLock::new(),
            me: me.clone(),
        })
    }

    /// The cloud machines run here from now on: their relays, wakes and setup are `cloud`'s.
    pub fn set_cloud(&self, cloud: Cloud) {
        if let Ok(mut slot) = self.cloud.lock() {
            *slot = Some(cloud);
        }
        self.changed("");
    }

    /// The cloud machines, once they run here.
    pub fn cloud_machines(&self) -> Option<Cloud> {
        self.cloud.lock().ok().and_then(|cloud| cloud.clone())
    }

    /// Where machine `id`'s relay events and statuses go: back here, as a server's do.
    pub fn sink(&self, machine: &str) -> Arc<dyn Sink> {
        Arc::new(MachineSink {
            machines: self.me.clone(),
            machine: machine.to_string(),
            agents: AgentNames::default(),
            replies: Arc::new(reply_recovery::ReplyRecovery::new(machine)),
        })
    }

    /// What the cloud machines said (`cloud:*`, `nexus_cloud::desktop`'s events), with the settings as they saved
    /// them: a machine added, forgotten or changed shows; a step or a GitHub code is read again.
    pub fn cloud_event(&self, event: &str, payload: &Value, settings: &Settings) {
        let machine = payload["machine"].as_str().unwrap_or_default().to_string();
        match event {
            "cloud:machines" | "cloud:state" => self.sync(settings),
            "cloud:github" => {
                if let Ok(mut github) = self.github.lock() {
                    github.insert(machine.clone(), payload.clone());
                }
            }
            nexus_cloud::desktop::codex_sign_in::EVENT => {
                if let Ok(mut codex) = self.codex.lock() {
                    codex.insert(machine.clone(), payload.clone());
                }
            }
            _ => {}
        }
        self.changed(&machine);
    }

    /// The latest word of Codex's sign-in on cloud machine `machine` (`cloud:codex`): `{state: code, code, link,
    /// expiresAt}`, `{state: done}` or `{state: failed, error}`. It stays until the next one.
    pub fn codex_login(&self, machine: &str) -> Option<Value> {
        self.codex.lock().ok()?.get(machine).cloned()
    }

    /// The latest word of the GitHub sign-in on cloud machine `machine` (`cloud:github`): `{state: code, code, link}`,
    /// `{state: done, user}` or `{state: failed, error}`. Taken once read when it is the last.
    pub fn github_login(&self, machine: &str) -> Option<Value> {
        let mut github = self.github.lock().ok()?;
        let login = github.get(machine).cloned()?;
        if login["state"] != "code" {
            github.remove(machine);
        }
        Some(login)
    }

    /// The Gateway the app signs in to. Another one closes the servers' previews: they belonged to the last sign-in.
    pub fn set_gateway(&self, gateway: &str) {
        let changed = match self.gateway.lock() {
            Ok(mut current) if *current != gateway => {
                *current = gateway.to_string();
                true
            }
            _ => false,
        };
        if changed {
            self.close_previews(None);
        }
    }

    /// Hears every change from now on, until the receiver is dropped.
    pub fn subscribe(&self) -> UnboundedReceiver<Changed> {
        let (sender, receiver) = unbounded();
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.push(sender);
        }
        receiver
    }

    fn changed(&self, machine: &str) {
        self.tell(machine, false);
    }

    fn tell(&self, machine: &str, streamed: bool) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.retain(|listener| {
                listener
                    .unbounded_send(Changed {
                        machine: machine.to_string(),
                        streamed,
                    })
                    .is_ok()
            });
        }
    }

    /// Connects to every server `settings` lists that is not connected yet, and closes those it no longer lists. Their
    /// hosts and sessions keep running there. The cloud machines it lists join too; their relays are the cloud
    /// machines' (`cloud.rs`).
    pub fn sync(&self, settings: &Settings) {
        self.sync_settings(settings, true);
    }

    /// Connect configured SSH hosts without restoring any account-backed machines.
    pub fn sync_device(&self, settings: &Settings) {
        self.sync_settings(settings, false);
    }

    fn sync_settings(&self, settings: &Settings, include_cloud: bool) {
        let saved: Vec<&MachineSetting> = settings
            .machines
            .iter()
            .filter(|machine| {
                (machine.kind == "ssh" && valid_destination(machine.ssh.trim()))
                    || (include_cloud && machine.kind == "cloud")
            })
            .collect();
        let mut gone = Vec::new();
        {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let mut servers = Vec::with_capacity(saved.len());
            let mut old: Vec<Server> = std::mem::take(&mut state.servers);
            for setting in saved {
                let kept = old.iter().position(|server| {
                    server.setting.id == setting.id
                        && match server.reach {
                            // The same server at the same address keeps its connection; a new address connects again.
                            Reach::Ssh(_) => setting.kind == "ssh" && server.setting.ssh == setting.ssh,
                            Reach::Cloud => setting.kind == "cloud",
                        }
                });
                match kept {
                    Some(at) => {
                        let mut server = old.remove(at);
                        server.setting = setting.clone();
                        servers.push(server);
                    }
                    None => servers.push(self.start(setting)),
                }
            }
            gone.extend(old);
            state.servers = servers;
        }
        for server in gone {
            if let Reach::Ssh(remote) = &server.reach {
                remote.close();
            }
            // Removed, or at another address: its forwards reach the old one.
            self.close_previews(Some(&server.setting.id));
            self.known_features.forget(&server.setting.id);
            self.logins.cancel(&server.setting.id);
            self.changed(&server.setting.id);
        }
    }

    /// Starts the connection to `setting`. The state's lock is held: the relay's first status can only land after it.
    /// A cloud machine's relay is the cloud machines' own.
    fn start(&self, setting: &MachineSetting) -> Server {
        let reach = if setting.kind == "cloud" {
            Reach::Cloud
        } else {
            let _inside = self.runtime.enter();
            Reach::Ssh(Remote::start_manual(
                (self.links)(setting),
                self.sink(&setting.id),
                self.backoff,
            ))
        };
        Server {
            setting: setting.clone(),
            reach,
            read: false,
            projects: Vec::new(),
            threads: HashMap::new(),
            followed: HashMap::new(),
            since_read: None,
        }
    }

    /// The app is quitting: the connections close; the hosts and their sessions keep running.
    pub fn shutdown(&self) {
        if let Ok(state) = self.state.lock() {
            for server in &state.servers {
                if let Reach::Ssh(remote) = &server.reach {
                    remote.close();
                }
            }
        }
        if let Some(cloud) = self.cloud_machines() {
            cloud.shutdown();
        }
        self.close_previews(None);
    }

    /// Where machine `machine`'s calls go. Read under the state's lock, then let go of it: the cloud machines take
    /// their own locks, and their events come back here.
    fn caller(&self, machine: &str) -> Result<Caller, String> {
        let reach = self.with_server(machine, |server| match &server.reach {
            Reach::Ssh(remote) => Some(remote.clone()),
            Reach::Cloud => None,
        });
        match reach {
            None => Err("No such machine.".into()),
            Some(Some(remote)) => Ok(Caller::Remote(remote)),
            Some(None) => Ok(match self.cloud_machines() {
                Some(cloud) => Caller::Cloud(cloud, machine.to_string()),
                None => Caller::Away,
            }),
        }
    }

    /// The machines connected now, by name, for the worktree sweep: each server's relay, and each cloud machine's
    /// while it is awake.
    pub fn connected_now(&self) -> Vec<(String, Remote)> {
        let saved: Vec<(String, String)> = match self.state.lock() {
            Ok(state) => state
                .servers
                .iter()
                .map(|server| (server.setting.id.clone(), machine_label(&server.setting, Room::Compact)))
                .collect(),
            Err(_) => return Vec::new(),
        };
        saved
            .into_iter()
            .filter_map(|(id, name)| Some((name, self.remote(&id).ok()?)))
            .filter(|(_, remote)| matches!(remote.status(), Status::Connected { .. }))
            .collect()
    }

    /// Whether machine `machine` is connected and its host names `feature` in its hello (`host.features`).
    pub fn has_feature(&self, machine: &str, feature: &str) -> bool {
        self.remote(machine).is_ok_and(|remote| {
            matches!(remote.status(), Status::Connected { host, .. } if host.features.iter().any(|named| named == feature))
        })
    }

    /// The name machine `machine`'s host gives itself, while it is connected (the Connection pane's execution host).
    pub fn connected_as(&self, machine: &str) -> Option<String> {
        match self.remote(machine).ok()?.status() {
            Status::Connected { host, .. } => Some(host.machine),
            _ => None,
        }
    }

    /// Machine `machine`'s relay: a server's, or a cloud machine's once it has one.
    pub(crate) fn remote(&self, machine: &str) -> Result<Remote, String> {
        match self.caller(machine)? {
            Caller::Remote(remote) => Ok(remote),
            Caller::Cloud(cloud, id) => cloud.remote(&id).ok_or_else(not_connected_yet),
            Caller::Away => Err(NOT_HERE.into()),
        }
    }

    fn with_server<T>(&self, machine: &str, read: impl FnOnce(&mut Server) -> T) -> Option<T> {
        let mut state = self.state.lock().ok()?;
        state
            .servers
            .iter_mut()
            .find(|server| server.setting.id == machine)
            .map(read)
    }

    /// The servers, in the order they were added.
    pub fn servers(&self) -> Vec<ServerView> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        state
            .servers
            .iter()
            .filter_map(|server| {
                let Reach::Ssh(remote) = &server.reach else {
                    return None;
                };
                Some(ServerView {
                    id: server.setting.id.clone(),
                    name: server.setting.name.clone(),
                    ssh: server.setting.ssh.clone(),
                    status: remote.status(),
                    busy: server
                        .threads
                        .values()
                        .filter(|thread| {
                            matches!(
                                thread.status,
                                ThreadStatus::Running | ThreadStatus::Approval | ThreadStatus::Starting
                            )
                        })
                        .count(),
                })
            })
            .collect()
    }

    /// The cloud machines, in the order they were saved: each as the cloud machines see it now, or as the Nexus app
    /// saved it while they do not run here.
    pub fn cloud(&self) -> Vec<CloudView> {
        let saved: Vec<(MachineSetting, bool)> = match self.state.lock() {
            Ok(state) => state
                .servers
                .iter()
                .filter(|server| matches!(server.reach, Reach::Cloud))
                .map(|server| (server.setting.clone(), server.read))
                .collect(),
            Err(_) => return Vec::new(),
        };
        let cloud = self.cloud_machines();
        saved
            .into_iter()
            .map(|(setting, read)| {
                let id = setting.id.clone();
                let (info, status, progress) = match &cloud {
                    Some(cloud) => {
                        let progress = cloud.progress(&id);
                        let view = cloud.view(setting);
                        (view.cloud, view.status, progress)
                    }
                    None => (setting.cloud.as_ref().map(CloudInfo::from), Status::Closed, None),
                };
                CloudView {
                    id,
                    info: info.unwrap_or_else(|| CloudInfo::from(&Default::default())),
                    status,
                    progress,
                    read,
                }
            })
            .collect()
    }

    /// What holds the computer awake on connected servers, including linked sessions hidden from the sidebar.
    pub fn holds(&self) -> Vec<nexus_workbench::awake::Hold> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        state
            .servers
            .iter()
            .flat_map(|server| server.threads.values())
            .flat_map(crate::keep_awake::summary_holds)
            .collect()
    }

    /// Every server's projects with their sessions, server by server in the order they were added.
    pub fn projects(&self) -> Vec<CodeProject> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        state
            .servers
            .iter()
            .flat_map(|server| {
                code::group(
                    server.projects.clone(),
                    server.threads.values().cloned(),
                    Some(&server.setting.id),
                )
            })
            .collect()
    }

    /// Every server's archived sessions.
    pub fn archived_sessions(&self) -> Vec<CodeSession> {
        let Ok(state) = self.state.lock() else {
            return Vec::new();
        };
        state
            .servers
            .iter()
            .flat_map(|server| {
                server
                    .threads
                    .values()
                    .filter(|thread| thread.archived && !thread.side_chat)
                    .map(|thread| {
                        let mut session = CodeSession::of(thread.clone());
                        session.machine = Some(server.setting.id.clone());
                        session
                    })
            })
            .collect()
    }

    /// Session `thread`'s transcript on server `machine`: every event held, from the first page on. None while its
    /// first page is on its way: this starts it. `older` reads the page before the first event held too.
    pub fn transcript(&self, machine: &str, thread: &str, older: bool) -> Option<Result<Transcript, String>> {
        let (start, before, answer) = self.with_server(machine, |server| {
            let followed = server.followed.entry(thread.to_string()).or_default();
            if let Some(error) = &followed.error {
                return (false, None, Some(Err(error.clone())));
            }
            if !followed.loaded {
                let start = !followed.loading;
                followed.loading = true;
                return (start, None, None);
            }
            let first = followed.events.keys().next().copied();
            let before = first.filter(|_| older && followed.more && !followed.loading_older);
            if before.is_some() {
                followed.loading_older = true;
            }
            let more = followed.more;
            let shown = followed
                .events
                .iter()
                .map(|(seq, (at, event))| (*seq, *at, event.clone()))
                .collect::<Vec<_>>();
            (false, before, Some(Ok((shown, more))))
        })?;
        if start {
            self.read_page(machine, thread, None);
        }
        if let Some(before) = before {
            self.read_page(machine, thread, Some(before));
        }
        // Reducing a long transcript must not hold the mutex that UI status reads use.
        answer.map(|answer| {
            answer.map(|(events, more)| {
                crate::stream::settle(
                    &crate::stream::DraftStore::Machine(machine.into()),
                    thread,
                    events.iter().map(|(_, _, event)| event),
                );
                Transcript {
                    more,
                    ..Transcript::of(events)
                }
            })
        })
    }

    /// The agent's slash commands in session `thread` on server `machine`, as it last reported them: None until a page
    /// that holds or carries a report arrives.
    pub fn commands(&self, machine: &str, thread: &str) -> Option<Vec<String>> {
        self.with_server(machine, |server| {
            server.followed.get(thread).and_then(Followed::commands)
        })
        .flatten()
    }

    /// Reads session `thread`'s latest events, then follows it; with `before`, the page before that event. A cloud
    /// machine's session reads Gateway's history first (`history.rs`), so it opens while its machine sleeps.
    fn read_page(&self, machine: &str, thread: &str, before: Option<i64>) {
        if !self.read_history(machine, thread, before) {
            self.relay_page(machine, thread, before);
        }
    }

    /// [`Machines::read_page`] from the machine itself, over its relay.
    fn relay_page(&self, machine: &str, thread: &str, before: Option<i64>) {
        self.relay_page_for(machine, thread, before, None);
    }

    fn relay_page_for(&self, machine: &str, thread: &str, before: Option<i64>, history_attempt: Option<u64>) {
        let (Ok(remote), Some(machines)) = (self.caller(machine), self.me.upgrade()) else {
            return;
        };
        let (machine, thread) = (machine.to_string(), thread.to_string());
        self.runtime.spawn_boxed(async move {
            let page = remote_page(&remote, &thread, before).await;
            // The latest page of a session shown from Gateway: Gateway can lag the machine by more than a page.
            let hole = match (&page, before) {
                (Ok(page), None) => page.events.first().map(|event| event.0).filter(|first| {
                    machines
                        .with_server(&machine, |server| {
                            server
                                .followed
                                .get(&thread)
                                .is_some_and(|followed| followed.hole_before(*first))
                        })
                        .unwrap_or(false)
                }),
                _ => None,
            };
            machines.with_server(&machine, |server| {
                let followed = server.followed.entry(thread.clone()).or_default();
                match page {
                    Ok(mut page) => {
                        // Only the latest page carries: an older one says nothing of the commands.
                        if before.is_none() {
                            followed.carried_commands = page.carried_commands.take();
                        }
                        page.apply(&thread, followed, before.is_some());
                    }
                    // An older page that failed leaves what is shown alone; the session asks again when it opens again.
                    Err(_) if before.is_some() => followed.loading_older = false,
                    Err(error) => followed.relay_failed(history_attempt, error),
                }
            });
            machines.changed(&machine);
            if let Some(first) = hole {
                history::bridge(&machines, &remote, &machine, &thread, first).await;
                machines.changed(&machine);
            }
        });
    }

    /// Server `machine` connected: read its projects and sessions, and read again the sessions that failed to read.
    fn connected(&self, machine: &str, replies: Option<reply_recovery::ConnectedReplies>) {
        let (Ok(remote), Some(machines)) = (self.caller(machine), self.me.upgrade()) else {
            return;
        };
        let retry: Vec<String> = self
            .with_server(machine, |server| {
                server
                    .followed
                    .iter_mut()
                    .filter(|(_, followed)| followed.error.is_some())
                    .map(|(id, followed)| {
                        followed.error = None;
                        followed.loading = true;
                        id.clone()
                    })
                    .collect()
            })
            .unwrap_or_default();
        for thread in retry {
            self.read_page(machine, &thread, None);
        }
        // Sessions shown from Gateway's history while the machine slept: what it logged since Gateway's copy.
        let kept: Vec<String> = self
            .with_server(machine, |server| {
                server
                    .followed
                    .iter()
                    .filter(|(_, followed)| followed.loaded && followed.history == Some(HistoryRead::Kept))
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for thread in kept {
            self.relay_page(machine, &thread, None);
        }
        self.with_server(machine, |server| server.since_read = Some(SinceRead::default()));
        self.hand_mcp_servers_to(machine);
        self.hand_subsessions_to(machine);
        let machine = machine.to_string();
        self.runtime.spawn_boxed(async move {
            let Ok(overview) = remote.call("wb_overview", json!({})).await else {
                machines.with_server(&machine, |server| server.since_read = None);
                return;
            };
            // Read one by one: one entry this build cannot read (a newer host wrote it) must not take every other
            // project and session off the list.
            let projects: Vec<Project> = each_readable(&machine, &overview["projects"]);
            let threads: Vec<ThreadSummary> = each_readable(&machine, &overview["threads"]);
            if let Some(replies) = &replies {
                let complete = overview["threads"]
                    .as_array()
                    .is_some_and(|entries| entries.len() == threads.len());
                replies.settle(&threads, complete);
                if let Ok(relay) = machines.remote(&machine) {
                    replies.refresh(relay, &machines.runtime);
                }
            }
            let told = machines.with_server(&machine, |server| server.read_overview(projects, threads));
            machines.run_hooks(told.into_iter().flatten());
            machines.changed(&machine);
            if machines.is_cloud(&machine) {
                machines.refresh_memory(&machine).await;
            }
        });
    }

    /// What server `machine` pushed: its projects, a session's summary, or a followed session's event.
    fn heard(&self, machine: &str, push: &Pushed, agents: &AgentNames, replies: &reply_recovery::ReplyRecovery) {
        let mut notify = None;
        let mut told = Vec::new();
        let mut streamed = false;
        let known = self.with_server(machine, |server| match push.event.as_str() {
            nexus_workbench::secret_files::CHANGED => true,
            "wb:projects" => {
                if let Ok(projects) = serde_json::from_value::<Vec<Project>>(push.payload.clone()) {
                    server.projects = projects;
                    if let Some(since) = &mut server.since_read {
                        since.projects_pushed = true;
                    }
                }
                true
            }
            "wb:thread" => {
                if let Ok(thread) = serde_json::from_value::<ThreadSummary>(push.payload.clone()) {
                    told = server.keep_thread(thread);
                }
                true
            }
            "wb:event" => {
                let Ok(stored) = serde_json::from_value::<StoredEvent>(push.payload.clone()) else {
                    return false;
                };
                let invalidated = self.result_revisions.event(machine, &stored);
                if let Some(message) =
                    crate::notify::message(&stored.event, agents.read(&stored.thread_id, &stored.event).as_deref())
                    && let Some(moment) = crate::notify::moment_of(&stored.event)
                {
                    let (title, body) = remote_notice(server, &stored.thread_id, &message);
                    let buttons = crate::notify::buttons(&stored.event);
                    notify = Some((moment, stored.thread_id.clone(), title, body, buttons));
                }
                told.extend(server.told_event(&stored));
                streamed = replies.event(&stored.thread_id, &stored.event);
                match server.followed.get_mut(&stored.thread_id) {
                    Some(followed) => {
                        followed.events.insert(stored.seq, (stored.at, stored.event));
                        true
                    }
                    None => invalidated,
                }
            }
            "wb:delta" => {
                if let Ok(delta) = serde_json::from_value::<Delta>(push.payload.clone())
                    && replies.delta(&delta)
                {
                    streamed = true;
                }
                false
            }
            _ => false,
        });
        if streamed {
            self.tell(machine, true);
        }
        self.run_hooks(told);
        if let Some((moment, thread, title, body, buttons)) = notify {
            crate::notify::show_moment(moment, Some(machine), &thread, &title, &body, buttons);
        }
        if known == Some(true) {
            self.changed(machine);
        }
    }

    pub(crate) fn result_revision(
        &self,
        machine: &str,
        thread: &str,
        seq: i64,
    ) -> crate::services::browser_calls::Guard {
        self.result_revisions.watch(machine, thread, seq)
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn result_event_for_test(&self, machine: &str, event: &StoredEvent) {
        self.result_revisions.event(machine, event);
    }

    /// Session `thread` on machine `machine`, as last read.
    pub fn thread(&self, machine: &str, thread: &str) -> Option<ThreadSummary> {
        self.with_server(machine, |server| server.threads.get(thread).cloned())
            .flatten()
    }

    /// Machine `machine`'s projects, as last read.
    pub fn projects_on(&self, machine: &str) -> Vec<Project> {
        self.with_server(machine, |server| server.projects.clone())
            .unwrap_or_default()
    }

    /// Clones `source` (a URL or GitHub's `owner/repo`) into `<parent>/<its name>` on server `machine`
    /// (`wb_project_clone`), as the Nexus app's `cloneProject` does. Answers the project's id; the project joins the
    /// server's list at once ([`Machines::call`]). Where it stands is [`Machines::clone_progress`] of `request`. A
    /// [`CallError::MaybeApplied`] leaves the clone's outcome unknown: git may still run there.
    pub async fn clone_project(
        &self,
        machine: &str,
        source: &str,
        parent: &str,
        request: &str,
    ) -> Result<String, CallError> {
        let args = json!({ "source": source, "parent": parent, "requestId": request });
        let project = answer(self.call_typed(machine, "wb_project_clone", args)).await?;
        serde_json::from_value::<Project>(project)
            .map(|project| project.id)
            // It answered, so the clone ran: what it made is unknown.
            .map_err(|_| CallError::MaybeApplied("The server answered something else.".into()))
    }

    /// Git's progress on clone `request` on server `machine` (`wb_project_clone_progress`): its stage and percentage.
    /// None before git said anything, or when the ask failed (the next ask reads it again).
    pub async fn clone_progress(&self, machine: &str, request: &str) -> Option<(String, Option<u8>)> {
        let asked = self
            .call(machine, "wb_project_clone_progress", json!({ "requestId": request }))
            .await;
        clone_stage(&asked.ok()?.ok()?)
    }

    /// Lets go of machine `machine` and what was read of it: a cloud machine deleted here (its setting is gone too).
    pub fn forget(&self, machine: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.servers.retain(|server| server.setting.id != machine);
        }
        self.changed(machine);
    }

    /// The server a session or a project is on; None when no server has it (this computer's). A cloud session is on
    /// its own machine even before that machine's sessions were read (it sleeps): its message then wakes it there,
    /// and the session on it (`t_…`) finds the machine too, as its start kept it.
    pub fn machine_of(&self, id: &str) -> Option<String> {
        let state = self.state.lock().ok()?;
        state
            .servers
            .iter()
            .find(|server| server.threads.contains_key(id) || server.projects.iter().any(|project| project.id == id))
            .or_else(|| {
                state.servers.iter().find(|server| {
                    server.setting.cloud.as_ref().is_some_and(|cloud| {
                        cloud.session_id.as_deref() == Some(id) || cloud.thread_id.as_deref() == Some(id)
                    })
                })
            })
            .map(|server| server.setting.id.clone())
    }

    /// Whether `machine` is a cloud machine, not a server reached over SSH.
    pub fn is_cloud(&self, machine: &str) -> bool {
        self.state.lock().is_ok_and(|state| {
            state
                .servers
                .iter()
                .any(|server| server.setting.id == machine && matches!(server.reach, Reach::Cloud))
        })
    }

    /// A `wb_*` call on server `machine`, with the arguments this computer's workbench takes. What it answers about a
    /// session (a new one, a change) is kept at once; the server's own push follows. Its error is for the person to
    /// read: a caller that decides whether to send the call again uses [`Machines::call_typed`].
    pub fn call(&self, machine: &str, call: &str, args: Value) -> oneshot::Receiver<Result<Value, String>> {
        self.call_as(machine, call, args, String::from)
    }

    /// [`Machines::call`], failing with what the failure means for the call ([`CallError`]). [`answer`] reads the
    /// receiver as one result.
    pub fn call_typed(&self, machine: &str, call: &str, args: Value) -> oneshot::Receiver<Result<Value, CallError>> {
        self.call_as(machine, call, args, |error| error)
    }

    fn call_as<E: Send + 'static>(
        &self,
        machine: &str,
        call: &str,
        args: Value,
        error: fn(CallError) -> E,
    ) -> oneshot::Receiver<Result<Value, E>> {
        let (answer, answered) = oneshot::channel();
        // A sleeping cloud machine wakes for a call the person makes, not for a read (`Cloud::call`).
        let remote = relayable(call).and_then(|()| self.caller(machine));
        let remote = match remote {
            Ok(remote) => remote,
            Err(refusal) => {
                let _ = answer.send(Err(error(CallError::NotSent(refusal))));
                return answered;
            }
        };
        let (machine, call, me) = (machine.to_string(), call.to_string(), self.me.clone());
        self.runtime.spawn_boxed(async move {
            let thread = args.get("threadId").and_then(Value::as_str).map(str::to_string);
            let result = remote.call(&call, args).await;
            if let (Ok(value), Some(machines)) = (&result, me.upgrade()) {
                machines.answered(&machine, &call, thread.as_deref(), value);
            }
            let _ = answer.send(result.map_err(error));
        });
        answered
    }

    /// The person's action on a session's shared terminal on server or cloud machine `machine`, from the window that
    /// checked it: the host's `host_terminal`, over SSH or through Gateway's relay (`Cloud::call`). A Commands pane's
    /// poll does not wake a sleeping cloud machine ([`nexus_remote::activity::terminal_wakes`]): it waits for the
    /// connection instead.
    pub fn terminal(
        &self,
        machine: &str,
        thread: &str,
        op: &str,
        args: Value,
    ) -> oneshot::Receiver<Result<Value, String>> {
        let (answer, answered) = oneshot::channel();
        let remote = match self.caller(machine) {
            Ok(Caller::Cloud(..))
                if !nexus_remote::activity::terminal_wakes(op)
                    && !self.has_feature(machine, nexus_workbench::terminal::FEATURE) =>
            {
                Err(not_connected_yet())
            }
            other => other,
        };
        let remote = match remote {
            Ok(remote) => remote,
            Err(error) => {
                let _ = answer.send(Err(error));
                return answered;
            }
        };
        let call = json!({ "threadId": thread, "op": op, "args": args });
        self.runtime.spawn_boxed(async move {
            let answered = remote.call(nexus_workbench::terminal::SERVICE_CALL, call).await;
            let _ = answer.send(answered.map_err(String::from));
        });
        answered
    }

    /// A message's files as machine `machine` takes them: small ones whole, larger ones uploaded there in pieces, for
    /// session `thread_id` only.
    pub async fn upload(
        &self,
        machine: &str,
        thread_id: &str,
        draft: &crate::attachments::Draft,
    ) -> Result<Vec<nexus_workbench::attachments::FileInput>, String> {
        crate::attachments::sendable_files(
            thread_id,
            draft,
            |chunk| {
                let answered = self.call(machine, "wb_attachment_chunk", json!(chunk));
                async move {
                    let value = answered.await.map_err(|_| ANSWER_LOST.to_string())??;
                    // An older or newer host: the parser's words go to the log, not to the person.
                    serde_json::from_value::<nexus_workbench::attachments::Progress>(value).map_err(|error| {
                        eprintln!("nexus-desktop: upload answer not read: {error}");
                        UPLOAD_UNREAD.to_string()
                    })
                }
            },
            |upload_id| {
                let answered = self.call(
                    machine,
                    "wb_attachment_cancel",
                    json!({ "uploadId": upload_id, "threadId": thread_id }),
                );
                async move { answered.await.map_err(|_| ANSWER_LOST.to_string())?.map(drop) }
            },
        )
        .await
    }

    /// Keeps what a call's answer says about the server's sessions.
    fn answered(&self, machine: &str, call: &str, thread: Option<&str>, value: &Value) {
        let mut told = Vec::new();
        let kept = self.with_server(machine, |server| {
            // A project added or changed there joins its list at once; the server's `wb:projects` brings the same.
            if call.starts_with("wb_project_")
                && let Ok(project) = serde_json::from_value::<Project>(value.clone())
            {
                if let Some(since) = &mut server.since_read {
                    since.projects.insert(project.id.clone());
                }
                match server.projects.iter_mut().find(|known| known.id == project.id) {
                    Some(known) => *known = project,
                    None => server.projects.push(project),
                }
                return true;
            }
            if call == "wb_thread_delete" {
                if let Some(thread) = thread {
                    if let Some(since) = &mut server.since_read {
                        since.threads.insert(thread.to_string());
                    }
                    server.threads.remove(thread);
                    server.followed.remove(thread);
                }
                return true;
            }
            match serde_json::from_value::<ThreadSummary>(value.clone()) {
                Ok(summary) => {
                    told = server.keep_thread(summary);
                    true
                }
                Err(_) => false,
            }
        });
        self.run_hooks(told);
        if kept == Some(true) {
            self.changed(machine);
        }
    }

    /// Where `machine`'s connection stands ([`nexus_remote::machine::Remote::retry_state`]); None when it has no relay
    /// here.
    pub fn retry_state(&self, machine: &str) -> Option<nexus_remote::retry::Retry> {
        self.remote(machine).ok().map(|remote| remote.retry_state())
    }

    /// A saved server's next try, once its wait is over ([`nexus_remote::machine::Remote::retry_if_due`]). The view
    /// that shows `machine` calls it while open.
    pub fn retry_if_due(&self, machine: &str) -> bool {
        self.remote(machine).is_ok_and(|remote| remote.retry_if_due())
    }

    /// "Retry": connect again now. A cloud machine wakes when it sleeps.
    pub fn reconnect(&self, machine: &str) -> Result<(), String> {
        match self.caller(machine)? {
            Caller::Remote(remote) => {
                remote.reconnect();
                Ok(())
            }
            Caller::Cloud(cloud, id) => cloud.wake(&id),
            Caller::Away => Err(NOT_HERE.into()),
        }
    }

    /// "Update now": the host's running sessions stop as when the app quits; each shows "Continue" afterwards.
    pub fn update(&self, machine: &str) -> oneshot::Receiver<Result<(), String>> {
        let (answer, answered) = oneshot::channel();
        match self.remote(machine) {
            Ok(remote) => {
                self.runtime.spawn_boxed(async move {
                    let _ = answer.send(remote.update().await);
                });
            }
            Err(error) => {
                let _ = answer.send(Err(error));
            }
        }
        answered
    }

    /// Reaches an SSH host before it is added ("Test connection"): ssh's own reason when it cannot.
    pub fn test(&self, ssh: &str) -> oneshot::Receiver<Result<ServerCheck, String>> {
        let ssh = ssh.trim().to_string();
        let (answer, answered) = oneshot::channel();
        if !valid_destination(&ssh) {
            let _ = answer.send(Err(format!("{ssh:?} is not an SSH host.")));
            return answered;
        }
        self.runtime.spawn_boxed(async move {
            let probe = nexus_remote::probe::probe(&Target::Ssh { destination: ssh }).await;
            let _ = answer.send(probe.map(|probe| ServerCheck::of(&probe)));
        });
        answered
    }

    /// What server `machine` has now (its sign-ins): the host's Nexus sign-in, Claude Code and Codex.
    pub fn probe(&self, machine: &str) -> oneshot::Receiver<Result<ServerCheck, String>> {
        let (answer, answered) = oneshot::channel();
        let Some(ssh) = self.ssh_of(machine) else {
            let _ = answer.send(Err("No such machine.".into()));
            return answered;
        };
        self.runtime.spawn_boxed(async move {
            let probe = nexus_remote::probe::probe(&Target::Ssh { destination: ssh }).await;
            let _ = answer.send(probe.map(|probe| ServerCheck::of(&probe)));
        });
        answered
    }

    /// Makes server `machine`'s host start on boot (`nexus-host service install --keep-running`). The host running
    /// now and its sessions go on.
    pub fn start_on_boot(&self, machine: &str) -> oneshot::Receiver<Result<(), String>> {
        let (answer, answered) = oneshot::channel();
        let Some(ssh) = self.ssh_of(machine) else {
            let _ = answer.send(Err("No such machine.".into()));
            return answered;
        };
        self.runtime.spawn_boxed(async move {
            let _ = answer.send(nexus_remote::probe::start_on_boot(&installer(&ssh)).await);
        });
        answered
    }

    /// Server `machine`'s SSH address; None for a cloud machine, reached where its last connect was.
    fn ssh_of(&self, machine: &str) -> Option<String> {
        self.with_server(machine, |server| match server.reach {
            Reach::Ssh(_) => Some(server.setting.ssh.clone()),
            Reach::Cloud => None,
        })
        .flatten()
    }

    /// Signs server `machine`'s host in to Nexus with its own device token. The code to approve goes to `codes`
    /// (`link`, `code`); answers once approved (the organization, when named) and the host restarted, then reconnects.
    pub fn sign_in(
        &self,
        machine: &str,
        gateway: &str,
        codes: UnboundedSender<(String, String)>,
    ) -> oneshot::Receiver<Result<Option<String>, String>> {
        let (answer, answered) = oneshot::channel();
        let (Some(ssh), Ok(remote), Some(machines)) = (self.ssh_of(machine), self.remote(machine), self.me.upgrade())
        else {
            let _ = answer.send(Err("No such machine.".into()));
            return answered;
        };
        let (machine, gateway) = (machine.to_string(), gateway.to_string());
        self.runtime.spawn_boxed(async move {
            let signed = machines
                .logins
                .sign_in(&machine, installer(&ssh), gateway, move |link, code| {
                    let _ = codes.unbounded_send((link.to_string(), code.to_string()));
                })
                .await;
            if signed.is_ok() {
                remote.reconnect();
            }
            let _ = answer.send(signed);
        });
        answered
    }

    /// Asks Settings › Remote servers to sign server `machine` in to Nexus: it opens that server's Sign-ins and starts
    /// the sign-in, now if the page is open, else when it opens.
    pub fn ask_sign_in(&self, machine: &str) {
        if let Ok(mut asked) = self.sign_in_asked.lock() {
            *asked = Some(machine.to_string());
        }
        self.changed(machine);
    }

    /// The server a chat asked to sign in, taken once read.
    pub fn take_sign_in_ask(&self) -> Option<String> {
        self.sign_in_asked.lock().ok()?.take()
    }

    /// Stops server `machine`'s sign-in on its way.
    pub fn cancel_sign_in(&self, machine: &str) {
        self.logins.cancel(machine);
    }
}

/// Whether a server in `status` clones a repository there: connected, and its host says it does (`clone.ts`
/// `cloneOffered`).
pub fn clones(status: &Status) -> bool {
    matches!(status, Status::Connected { host, .. } if host.features.iter().any(|feature| feature == nexus_workbench::clone::FEATURE))
}

/// The entries of `list` (a JSON array) that this build can read, in order. The others are left out, and the log says
/// how many: they come from a host newer than this build.
fn each_readable<T: serde::de::DeserializeOwned>(machine: &str, list: &Value) -> Vec<T> {
    let entries = list.as_array().map(Vec::as_slice).unwrap_or_default();
    let read: Vec<T> = entries
        .iter()
        .filter_map(|entry| serde_json::from_value(entry.clone()).ok())
        .collect();
    if read.len() < entries.len() {
        eprintln!(
            "nexus-desktop-gpui: machines: {machine}: left out {} entries this build cannot read",
            entries.len() - read.len()
        );
    }
    read
}

/// A `wb_project_clone_progress` answer as a stage and a percentage; None while git said nothing yet (`null`).
fn clone_stage(progress: &Value) -> Option<(String, Option<u8>)> {
    let stage = progress.get("stage")?.as_str()?.to_string();
    let percent = progress
        .get("percent")
        .and_then(Value::as_u64)
        .and_then(|percent| u8::try_from(percent).ok());
    Some((stage, percent))
}

/// A server session's notification: its title (the session's name, its project and the server's name) and its body
/// (`message`, then its agent and model). A cloud machine is not named: it runs this one session, and its name is the
/// session's first prompt, so the title would say the session twice.
fn remote_notice(server: &Server, thread_id: &str, message: &str) -> (String, String) {
    let name = (!matches!(server.reach, Reach::Cloud)).then_some(server.setting.name.as_str());
    notice_on(&server.threads, &server.projects, name, thread_id, message)
}

/// [`remote_notice`] from what the server pushed: its sessions, its projects and the name to show, if any.
fn notice_on(
    threads: &HashMap<String, ThreadSummary>,
    projects: &[Project],
    server: Option<&str>,
    thread_id: &str,
    message: &str,
) -> (String, String) {
    let session = threads.get(thread_id);
    let project = session.and_then(|session| {
        projects
            .iter()
            .find(|project| project.id == session.project_id)
            .map(|project| project.name.as_str())
    });
    let title = crate::notify::title(session, "", project, server);
    let context = session.map(crate::notify::context);
    (title, crate::notify::body(message, context.as_deref()))
}

/// The hosts the person's `~/.ssh/config` names, for "Add a server".
pub fn ssh_hosts() -> Vec<String> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from);
    home.map(|home| nexus_remote::ssh_config::hosts(&home))
        .unwrap_or_default()
}

#[path = "machines/history.rs"]
mod history;
pub use history::{HistoryRead, OMITTED};

#[path = "machines/previews.rs"]
mod previews;

#[path = "machines/features.rs"]
mod features;

#[cfg(any(test, feature = "test-support"))]
// Test code. With `test-support` and no `test`, the app's tests use some helpers here and the crate's own tests the rest.
#[cfg_attr(not(test), allow(dead_code, unused_imports, clippy::disallowed_methods))]
#[path = "machines/tests.rs"]
pub mod tests;

#[cfg(all(test, unix))]
#[path = "machines/sshd.rs"]
mod sshd;

#[path = "machines/pull_sessions.rs"]
mod pull_sessions;

#[path = "machines/editor_target.rs"]
mod editor_target;

struct RemotePage {
    events: Vec<(i64, i64, WbEvent)>,
    more: bool,
    carried_commands: Option<(i64, Vec<String>)>,
    relay: Remote,
}

impl RemotePage {
    fn apply(self, thread: &str, followed: &mut Followed, older: bool) {
        let rows = self
            .events
            .first()
            .zip(self.events.last())
            .map(|(first, last)| (first.0, last.0));
        followed.take_page(self.events, self.more, older);
        self.relay.note_transcript_read(thread, rows);
    }
}

/// Session `thread`'s page before `before` (the latest without it) from the machine behind `remote`.
async fn remote_page(remote: &Caller, thread: &str, before: Option<i64>) -> Result<RemotePage, String> {
    let (relay, page) = remote
        .call_with_remote(
            "wb_thread_page",
            json!({ "threadId": thread, "beforeSeq": before, "limit": code::EVENTS }),
        )
        .await?;
    let more = page.get("more").and_then(Value::as_bool).unwrap_or(false);
    // What it carries only fills the slash menu: one this build cannot read leaves the menu with Nexus's commands.
    let carried = serde_json::from_value::<Vec<StoredEvent>>(page.get("carried").cloned().unwrap_or(Value::Null))
        .unwrap_or_default()
        .into_iter()
        .rev()
        .find_map(|stored| match stored.event {
            WbEvent::Commands { commands } => Some((stored.seq, commands)),
            _ => None,
        });
    serde_json::from_value::<Vec<StoredEvent>>(page.get("events").cloned().unwrap_or(Value::Null))
        .map(|events| {
            let events = events
                .into_iter()
                .map(|stored| (stored.seq, stored.at, stored.event))
                .collect();
            RemotePage {
                events,
                more,
                carried_commands: carried,
                relay,
            }
        })
        .map_err(|error| format!("The server's answer to wb_thread_page: {error}"))
}
