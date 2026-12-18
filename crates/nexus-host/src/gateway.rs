//! The host's [`Host`] and [`Machine`]: agents start through Nexus Gateway the way the desktop app starts them
//! (nexus-client's `agents` module), with the host's own device token
//! (a private plan doc, section 4). What the desktop reads from its settings and keychain (MCP servers, extra
//! plan accounts) is not on a host in v1, except what the files in the host's folder add ([`crate::agent_files`]);
//! notifications are the app's, from the pushed events.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::future::BoxFuture;
use nexus_client::agent_setup::subscriptions_allowed;
use nexus_client::agents;
use nexus_client::commit_trailer::{self, Surface};
use nexus_client::{Client, ClientOptions};
use nexus_workbench::agent_launch::gateway::{HostSetup, Placement, Start};
use nexus_workbench::agent_launch::{
    AutoContext, Catalog, LocalLaunch, SessionKeyPolicy, admit_local_launch, agent_tools_key_for, load_catalog,
    model_key,
};
use nexus_workbench::api::{AgentInfo, Machine};
use nexus_workbench::driver::label;
use nexus_workbench::event::{SessionAgent, Usage, Via};
use nexus_workbench::nexus_runtime;
use nexus_workbench::process::{self, Shell};
use nexus_workbench::provider::LocalProvidersOptIn;
use nexus_workbench::session_scope::SessionScope;
use nexus_workbench::{Emit, Host, Launch, LaunchRequest, ProcessEnd, accounts, agent_cli_config};
use serde_json::{Value, json};

use crate::agent_files::AgentFiles;
use crate::child_gateway::{CloudChildren, LocalChildren};
use crate::secrets::{HistorySecrets, UNAVAILABLE, UploadSecrets};
use crate::server::Hub;

/// `x-nexus-client` on the host's Gateway calls (the audit log's surface).
pub fn client_options(gateway: &str, token: Option<String>) -> ClientOptions {
    ClientOptions {
        api_key: token,
        client: Some(format!("desktop-host/{}", crate::VERSION)),
        user_agent: Some(format!("nexus-host/{}", crate::VERSION)),
        ..ClientOptions::new(gateway)
    }
}

/// How long a plan launch on a cloud machine waits for the person's sign-in before it is refused. Over SSH the app
/// asks every 5 seconds whether the machine's setup is over, then writes `agent.env`. It is under the minute
/// `nexus-host stop` waits for a host to end.
const PLAN_SIGN_IN_WAIT: Duration = Duration::from_secs(45);

/// How often a waiting plan launch reads `agent.env` again.
const PLAN_SIGN_IN_POLL: Duration = Duration::from_millis(250);

/// How long a local plan probe stays fresh for Auto routing before re-probing.
const PLANS_CACHE_TTL: Duration = Duration::from_secs(120);

type PlansCache = Option<(Instant, Vec<nexus_workbench::plans::PlanUsage>)>;

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Gateway's calls with the machine's own token, kept in step with the credentials file. Gateway rewrites that file
/// with a fresh token when a cloud machine wakes, and the host keeps its memory across a wake, so a token taken once
/// goes stale. [`TokenClient::client`] reads the file before each call and builds a new client when the token changed.
/// Each fresh token is remembered for history redaction, as the first one is.
pub(crate) struct TokenClient {
    held: RwLock<Held>,
    /// The Gateway these calls go to: a wake writes a token, not another Gateway.
    gateway: String,
    /// The file to follow. None: the token stays as it was (a call no wake can rewrite).
    credentials: Option<PathBuf>,
    secrets: Option<HistorySecrets>,
}

struct Held {
    client: Client,
    token: String,
}

impl TokenClient {
    /// Calls `gateway` with `token`.
    pub(crate) fn new(gateway: &str, token: Option<String>) -> TokenClient {
        let client = Client::new(client_options(gateway, token.clone()));
        TokenClient {
            held: RwLock::new(Held {
                client,
                token: token.unwrap_or_default(),
            }),
            gateway: gateway.to_string(),
            credentials: None,
            secrets: None,
        }
    }

    /// Follows the token in `credentials` from the next call on.
    pub(crate) fn following(mut self, credentials: PathBuf) -> TokenClient {
        self.credentials = Some(credentials);
        self
    }

    /// Remembers each fresh token, so a session's history and outputs are redacted with it.
    pub(crate) fn remembering(mut self, secrets: HistorySecrets) -> TokenClient {
        self.secrets = Some(secrets);
        self
    }

    /// The client for the token the file holds now. A changed token makes a new client; every other call reuses the
    /// one it has.
    pub(crate) fn client(&self) -> Client {
        let mut held = self.held.write().unwrap_or_else(|error| error.into_inner());
        if let Some(fresh) = self
            .credentials
            .as_deref()
            .and_then(|path| crate::files::changed_credentials(path, &held.token))
        {
            if let Some(secrets) = &self.secrets {
                secrets.remember([fresh.token.as_str()]);
            }
            held.client = Client::new(client_options(&self.gateway, Some(fresh.token.clone())));
            held.token = fresh.token;
        }
        held.client.clone()
    }

    /// Whether the credentials file holds another token than the one this client last used. A pure read, for a
    /// caller that waits after a refusal and must not miss a wake ([`refused_wait`]).
    pub(crate) fn token_changed(&self) -> bool {
        let held = self.held.read().unwrap_or_else(|error| error.into_inner());
        self.credentials
            .as_deref()
            .is_some_and(|path| crate::files::changed_credentials(path, &held.token).is_some())
    }
}

/// How often a refused wait looks at the credentials file for a wake's fresh token.
const TOKEN_LOOK: Duration = Duration::from_secs(1);

/// Waits `wait` after a refusal, or less when `changed` turns true: a wake writes a fresh token and revokes the old,
/// so the long recheck ends at once and the next call carries the fresh token.
pub(crate) async fn refused_wait(wait: Duration, changed: impl Fn() -> bool) {
    let deadline = Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if changed() || left.is_zero() {
            return;
        }
        tokio::time::sleep(left.min(TOKEN_LOOK)).await;
    }
}

/// On a cloud machine, adds the project's secrets for the run to an agent's environment ([`crate::project_secrets`]):
/// names it has already win. When Nexus cannot give them, the agent does not start, and the reason holds no value.
/// Elsewhere (no `cloud.json` in `dir`), nothing is asked.
async fn project_secrets_into(dir: &Path, agent: &str, env: &mut HashMap<String, String>) -> Result<(), String> {
    let secrets = crate::project_secrets::FromNexus::in_dir(dir)
        .fetch(nexus_workbench::project_env::Phase::Run)
        .await
        .map_err(|why| format!("{agent} can't start: Nexus did not give this project's secrets ({why}). Try again."))?;
    let added = crate::project_secrets::add_to(env, &secrets);
    if added > 0 {
        eprintln!("nexus-host: {agent} starts with {added} of the project's secrets");
    }
    Ok(())
}

/// The environment agents start with: the host's, with a `PATH` that also has where agents are usually installed
/// (`~/.local/bin`, npm's global folder). Provisioned machines use the GitHub CLI wrapper for a credential per call.
/// Other machines use the session's GitHub token when the host holds one. The login shell's `PATH` is asked once.
fn agent_env(shell: &Shell) -> HashMap<String, String> {
    static PATH: OnceLock<String> = OnceLock::new();
    let mut env: HashMap<String, String> = std::env::vars().collect();
    let home = env.get("HOME").map(PathBuf::from);
    let current = std::env::var("PATH").ok();
    let path = match shell {
        Shell::Login => PATH
            .get_or_init(|| process::agent_path(current.as_deref(), home.as_deref(), shell))
            .clone(),
        Shell::Plain(_) => process::agent_path(current.as_deref(), home.as_deref(), shell),
    };
    if let Some(home) = &home
        && crate::files::Paths::from_env(home)
            .dir
            .join(crate::git_push::GH_MARKER)
            .is_file()
    {
        let shim = home.join(".local/bin");
        let dirs = std::iter::once(shim).chain(std::env::split_paths(&path));
        let path = std::env::join_paths(dirs).map_or(path, |paths| paths.to_string_lossy().into_owned());
        env.insert("PATH".into(), path);
        crate::git_push::no_prompts(&mut env);
    } else {
        env.insert("PATH".into(), path);
        crate::git_push::add_agent_token(&mut env);
    }
    env
}

fn find(agent: SessionAgent, shell: &Shell) -> Option<PathBuf> {
    let env = agent_env(shell);
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    nexus_workbench::agent_launch::find(agent, &env, &cwd)
}

/// A server's own plan readings: each installed agent's own login and its limits, as the agent reports them, with
/// the environment it would bill elsewhere with left out. A server keeps no extra accounts. Rotation and Auto read it
/// ([`crate::local::set_plans`]), so Auto on a server knows which of its plan's models have room.
pub fn host_plans(shell: Shell) -> crate::local::PlanProbe {
    Arc::new(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
            return Vec::new();
        };
        let probes: Vec<_> = SessionAgent::ALL
            .into_iter()
            .filter(|agent| nexus_workbench::harness::harness(*agent).plan_payer().is_some())
            .filter_map(|agent| {
                let program = find(agent, &shell)?;
                let mut env = agent_env(&shell);
                for name in agent
                    .coding()
                    .map_or(&[][..], |coding| coding.entry().billing.plan_overrides)
                {
                    env.remove(*name);
                }
                nexus_workbench::harness::harness(agent).read_plan(
                    nexus_workbench::harness::PlanProbe {
                        program,
                        env,
                        account: None,
                        dir: None,
                        cwd: None,
                    },
                    if nexus_workbench::harness::harness(agent).reads_plan_on_demand() {
                        nexus_workbench::harness::PlanDepth::CachedOnly
                    } else {
                        nexus_workbench::harness::PlanDepth::Limits
                    },
                )
            })
            .collect();
        runtime.block_on(futures::future::join_all(probes))
    })
}

/// `<path> --version`, once per path, giving up after five seconds.
fn version(path: &Path, shell: &Shell) -> Option<String> {
    static VERSIONS: OnceLock<std::sync::Mutex<HashMap<PathBuf, Option<String>>>> = OnceLock::new();
    let versions = VERSIONS.get_or_init(Default::default);
    if let Some(known) = versions.lock().ok().and_then(|v| v.get(path).cloned()) {
        return known;
    }
    let found = version_of(path, shell);
    if let Ok(mut versions) = versions.lock() {
        versions.insert(path.to_path_buf(), found.clone());
    }
    found
}

fn version_of(path: &Path, shell: &Shell) -> Option<String> {
    let mut version = process::command(path);
    version
        .arg("--version")
        .env("PATH", agent_env(shell).get("PATH").cloned().unwrap_or_default());
    let (status, stdout) = process::stdout_within(version, Duration::from_secs(5))?;
    // Only the first line: a leftover process may print into the output after the command exited.
    let line = stdout.lines().map(str::trim).find(|line| !line.is_empty())?;
    status.success().then(|| line.to_string())
}

/// Gateway refused an end for good (an unknown session, say); anything else is worth asking again.
fn end_refused(error: &nexus_client::Error) -> bool {
    matches!(error, nexus_client::Error::Core(core)
        if (400..500).contains(&core.status) && !matches!(core.status, 401 | 403 | 408 | 429))
}

/// One call at these prices per million tokens, cache reads at a tenth of input and writes at 1.25 times.
fn list_price(input: f64, output: f64, usage: &Usage) -> f64 {
    let input_tokens =
        usage.input_tokens as f64 + usage.cache_read_tokens as f64 * 0.1 + usage.cache_write_tokens as f64 * 1.25;
    (input_tokens * input + usage.output_tokens as f64 * output) / 1_000_000.0
}

/// Starts agents through Gateway with the host's own token, and pushes what the workbench shows to the [`Hub`].
pub struct HeadlessHost {
    /// The sign-in agents start on. A server's comes from `nexus-host login`; the desktop app's own service is handed
    /// the app's ([`HeadlessHost::sign_in`]) and can be handed another (a sign-in to another organization).
    sign_in: Arc<RwLock<SignIn>>,
    /// The file this host's sign-in is saved in, when it follows it: a cloud wake writes a fresh token there
    /// ([`HeadlessHost::reload_credentials`]).
    credentials: RwLock<Option<PathBuf>>,
    /// The desktop app's service only: session sync with the app's device key ([`crate::local_sync`]).
    local_sync: crate::local_sync::LocalSync,
    /// Where Codex's catalog is written.
    data: PathBuf,
    hub: Hub,
    prices: Arc<RwLock<Catalog>>,
    plans_cache: Arc<RwLock<PlansCache>>,
    /// `agent.env` and `mcp.json` in the host's folder, read at each start ([`AgentFiles`]).
    files: Arc<AgentFiles>,
    history_secrets: Option<HistorySecrets>,
    /// Session sync's backend while this server is a trusted device ([`crate::session_sync`]); none, the default,
    /// syncs nothing.
    sync: Arc<crate::session_sync::HostSync>,
    /// The built-in Nexus server and the app's socket its agents get ([`crate::app_relay`]).
    app_tools: OnceLock<Arc<crate::app_relay::AppTools>>,
    /// A cloud machine only: this binary, which serves its agents the built-in Nexus server, and the notes' read-only
    /// copy ([`crate::cloud_tools`]).
    cloud_tools: OnceLock<crate::cloud_tools::Source>,
    /// A cloud machine only: the owner key its cloud subsessions use ([`crate::owner_key`]).
    owner_keys: Arc<crate::owner_key::OwnerKeys>,
    /// The shell the agents' `PATH` is asked of: the login shell, or `/bin/sh` in tests ([`Shell`]).
    shell: Shell,
    /// A server only: the native sessions it runs, and its hold on each ([`crate::session_runner`]).
    runners: OnceLock<Arc<crate::session_runner::SessionRunners>>,
    /// A remote server (`Mode::Server`), not this computer's background service (`Mode::Local`). A server refuses an
    /// agent whose sessions never run on a remote server (`SessionFeatures::local_only`).
    on_server: bool,
    local_providers_opt_in: LocalProvidersOptIn,
    program_override: OnceLock<PathBuf>,
    /// The agents' own empty CLI config, in `data`: on a server with [`agent_cli_config::HOST_FLAG`] on, on the app's
    /// service with the app's [`agent_cli_config::FLAG`]. Never on a cloud machine, whose agents' `NEXUS_CONFIG`
    /// already names a config of the session's own ([`AgentFiles::nexus_cli`]).
    empty_cli_config: bool,
    /// How long a plan launch on a cloud machine waits for the person's sign-in ([`PLAN_SIGN_IN_WAIT`]); shorter in
    /// tests.
    plan_sign_in_wait: Duration,
    /// How long a plan launch on a cloud machine waits for the agent's own sign-in there, made with its device code
    /// ([`nexus_workbench::cloud_agent::DEVICE_SIGN_IN_WAIT`]); shorter in tests.
    device_sign_in_wait: Duration,
    /// Where a plan launch looks for the machine's own sign-in: the agents' environment, or a test's.
    plan_sign_in_env: Option<HashMap<String, String>>,
}

/// One Gateway sign-in.
#[derive(Clone, Default)]
struct SignIn {
    /// None until signed in: every start then says to sign in.
    client: Option<Client>,
    gateway: String,
    token: Option<String>,
    /// The organization it is for, as sessions are scoped (`<gateway>|<org>`): a launch for another is refused, so a
    /// session never runs on this token in an organization it doesn't belong to.
    scope: SessionScope,
    local_account_pending: bool,
}

impl SignIn {
    fn check_saved_provider(&self, on_server: bool) -> Result<(), String> {
        if self.client.is_some() || self.token.is_some() || self.local_account_pending {
            return Err(nexus_workbench::provider::saved_provider_refusal(true));
        }
        if on_server || !self.scope.is_local() {
            return Err(nexus_workbench::provider::saved_provider_refusal(false));
        }
        Ok(())
    }

    fn local_launch<'a>(
        &self,
        request: &LaunchRequest,
        on_server: bool,
        mode: &'a LocalProvidersOptIn,
    ) -> Option<LocalLaunch<'a>> {
        if on_server || (self.local_account_pending && request.provider.is_some()) {
            return None;
        }
        let signed_in = self.client.is_some() || self.token.is_some();
        let keeps_subscription = self.client.is_some() && self.token.is_some() && request.provider.is_none();
        let scope = if keeps_subscription {
            &request.scope
        } else {
            &self.scope
        };
        if signed_in && !keeps_subscription {
            return None;
        }
        admit_local_launch(request, scope, mode)
    }

    fn new(gateway: &str, token: Option<String>, scope: SessionScope) -> SignIn {
        SignIn {
            client: token
                .as_ref()
                .map(|token| Client::new(client_options(gateway, Some(token.clone())))),
            gateway: gateway.to_string(),
            token,
            scope,
            local_account_pending: false,
        }
    }
}

impl HeadlessHost {
    /// Gives `.agents/resume` the host environment and GitHub credentials from `agent.env`.
    /// Returns `None` until `agent.env` contains an allowed pair.
    /// The filter keeps plan sign-ins out of the hook environment and provides no OS-level isolation.
    pub fn resume_env(&self) -> Option<Vec<(String, String)>> {
        self.files.hook_env(|| agent_env(&self.shell))
    }

    /// `on_server`: a remote server, not the desktop app's own service ([`HeadlessHost::on_server`]).
    pub fn new(
        credentials: Option<&crate::files::Credentials>,
        data: PathBuf,
        hub: Hub,
        shell: Shell,
        on_server: bool,
        local_providers_opt_in: LocalProvidersOptIn,
    ) -> HeadlessHost {
        let (gateway, token) = match credentials {
            Some(c) => (c.gateway.clone(), Some(c.token.clone())),
            None => (String::new(), None),
        };
        let org = credentials.and_then(|c| c.org.clone()).unwrap_or_default();
        let history_secrets = on_server.then(HistorySecrets::default);
        if let (Some(secrets), Some(token)) = (&history_secrets, &token) {
            secrets.remember([token.as_str()]);
        }
        HeadlessHost {
            sign_in: Arc::new(RwLock::new(SignIn::new(
                &gateway,
                token,
                SessionScope::from(format!("{gateway}|{org}")),
            ))),
            credentials: RwLock::new(None),
            local_sync: Default::default(),
            files: Arc::new(
                AgentFiles::new(data.clone())
                    .with_history_secrets(history_secrets.clone())
                    .with_cli_redaction(
                        std::env::var(crate::agent_files::CLI_REDACTION_ENV).is_ok_and(|value| value == "1"),
                    ),
            ),
            history_secrets,
            data,
            hub,
            prices: Arc::default(),
            plans_cache: Arc::new(RwLock::new(None)),
            sync: Default::default(),
            app_tools: OnceLock::new(),
            cloud_tools: OnceLock::new(),
            owner_keys: Arc::default(),
            shell,
            runners: OnceLock::new(),
            on_server,
            local_providers_opt_in,
            program_override: OnceLock::new(),
            empty_cli_config: if on_server {
                agent_cli_config::host_enabled()
            } else {
                agent_cli_config::enabled()
            },
            plan_sign_in_wait: PLAN_SIGN_IN_WAIT,
            device_sign_in_wait: nexus_workbench::cloud_agent::DEVICE_SIGN_IN_WAIT,
            plan_sign_in_env: None,
        }
    }

    /// The environment a launch reads the machine's own sign-ins in: a test's, else the agents'.
    fn sign_in_env(&self) -> HashMap<String, String> {
        self.plan_sign_in_env.clone().unwrap_or_else(|| agent_env(&self.shell))
    }

    /// Gives the agents their own empty CLI config, or not, whatever the switches say.
    #[cfg(all(test, unix))]
    pub(crate) fn with_empty_cli_config(mut self, on: bool) -> HeadlessHost {
        self.empty_cli_config = on;
        self
    }

    pub(crate) fn history_inputs(&self) -> Option<(Arc<AgentFiles>, HistorySecrets)> {
        Some((self.files.clone(), self.history_secrets.clone()?))
    }

    pub(crate) fn history_secrets(&self) -> Option<&HistorySecrets> {
        self.history_secrets.as_ref()
    }

    pub(crate) fn upload_secrets(&self) -> Option<UploadSecrets> {
        let (files, values) = self.history_inputs()?;
        Some(UploadSecrets { files, values })
    }

    pub(crate) async fn redact_mcp_body(&self, mut body: Value) -> Result<Value, String> {
        let secrets = self.upload_secrets().ok_or(UNAVAILABLE)?;
        let redactor = secrets.snapshot().await.map_err(|_| UNAVAILABLE)?;
        tokio::task::spawn_blocking(move || {
            redactor.json_content(&mut body).map_err(|_| UNAVAILABLE)?;
            Ok(body)
        })
        .await
        .map_err(|_| UNAVAILABLE)?
        .map_err(str::to_owned)
    }

    /// Runs native sessions from now on: each agent of one starts with its runner's fence. A server only.
    pub fn set_session_runners(&self, runners: Arc<crate::session_runner::SessionRunners>) {
        let _ = self.runners.set(runners);
    }

    /// Gives the agents started from now on the built-in Nexus server and the app's socket.
    pub fn set_app_tools(&self, tools: crate::app_relay::AppTools) {
        let redaction_dir = self.history_secrets().map(|_| self.data.clone());
        let _ = self.app_tools.set(Arc::new(tools.with_redaction_dir(redaction_dir)));
    }

    /// Gives the agents started from now on the built-in Nexus server, served by `host.program`, with the notes' read-only
    /// copy. A cloud machine only.
    pub fn set_cloud_tools(self: &Arc<Self>, host: crate::cloud_tools::CloudHost) {
        let weak = Arc::downgrade(self);
        let current: crate::app_relay::Current =
            Arc::new(move || weak.upgrade().map(|host| host.signed_in()).unwrap_or_default());
        // This socket only issues launch settings. It has no app clients or tool grants.
        let launcher = match crate::app_relay::AppRelay::bind(Hub::new(), current) {
            Ok(launcher) => Some(launcher),
            Err(error) => {
                eprintln!("nexus-host: the cloud MCP launcher: {error}");
                None
            }
        };
        let _ = self.cloud_tools.set(crate::cloud_tools::Source { host, launcher });
    }

    pub fn app_tools(&self) -> Option<Arc<crate::app_relay::AppTools>> {
        self.app_tools.get().cloned()
    }

    /// What the service is signed in to now, for the app's socket: the scope and the sign-in's identity.
    pub fn signed_in(&self) -> (String, String) {
        let current = self.current();
        let identity = current
            .token
            .as_deref()
            .map(nexus_workbench::session_choice::sign_in_identity)
            .unwrap_or_default();
        (current.scope.into_text(), identity)
    }

    /// Session sync in the desktop app's service, with the device key of the app's sign-in.
    pub fn local_sync(&self) -> &crate::local_sync::LocalSync {
        &self.local_sync
    }

    /// Session sync's slot, which `serve` fills once this server's device is trusted.
    pub fn sync(&self) -> Arc<crate::session_sync::HostSync> {
        self.sync.clone()
    }

    fn current(&self) -> SignIn {
        self.sign_in.read().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn client(&self) -> Option<Client> {
        // A wake writes a fresh token: read it before every call, so no call waits for the heartbeat.
        self.reload_credentials();
        self.current().client
    }

    /// The token this host signs in with now (the tests read a reload's effect).
    #[cfg(test)]
    pub(crate) fn token(&self) -> Option<String> {
        self.current().token
    }

    /// The scope of the sessions this host runs: its Gateway and organization, as the desktop app scopes them.
    pub fn scope(&self) -> String {
        self.session_scope().into_text()
    }

    pub(crate) fn session_scope(&self) -> SessionScope {
        self.current().scope
    }

    /// A local app peer may keep subscription access while its account's organization is still unknown.
    pub(crate) fn set_local_account_pending(&self, pending: bool) -> Result<(), String> {
        let mut sign_in = self.sign_in.write().map_err(|error| error.to_string())?;
        if self.on_server || !sign_in.scope.is_local() || sign_in.client.is_some() || sign_in.token.is_some() {
            return Err("This Nexus host is not in the local workspace.".into());
        }
        sign_in.local_account_pending = pending;
        Ok(())
    }

    /// Signs in with `token` at `gateway`, for the sessions of `scope`; agents started from now on use it. The desktop
    /// app's service only: a server signs in with its own device token (a private plan doc, section 4).
    pub fn sign_in(&self, gateway: &str, token: &str, scope: &str) {
        let gateway = gateway.trim_end_matches('/');
        let next = SignIn::new(gateway, Some(token.to_string()), SessionScope::from(scope));
        if let Ok(mut current) = self.sign_in.write() {
            *current = next;
        }
    }

    /// Follows `path` for this host's own sign-in from now on ([`HeadlessHost::reload_credentials`]).
    pub fn follow_credentials(&self, path: PathBuf) {
        if let Ok(mut followed) = self.credentials.write() {
            *followed = Some(path);
        }
    }

    /// Signs in again when the credentials file holds another token, and returns true when it did. Gateway rewrites
    /// that file with a fresh token when a cloud machine wakes, and this process keeps its memory (and its first
    /// sign-in) across a wake. Only a server follows the file (never the app's own service). A file that is gone or
    /// unchanged leaves the sign-in as it is.
    ///
    /// A fresh token replaces the token alone: the Gateway and the organization's scope stay as they were, because a
    /// wake changes the token and never the organization. A host that started with no token has no scope to keep, so
    /// it takes the file's Gateway and organization too.
    pub fn reload_credentials(&self) -> bool {
        if !self.on_server {
            return false;
        }
        let path = self.credentials.read().ok().and_then(|path| path.clone());
        let Some(path) = path else { return false };
        let current = self.current();
        let token = current.token.as_deref().unwrap_or_default();
        let Some(fresh) = crate::files::changed_credentials(&path, token) else {
            return false;
        };
        if let Some(secrets) = &self.history_secrets {
            secrets.remember([fresh.token.as_str()]);
        }
        let next = if current.token.is_some() {
            SignIn {
                client: Some(Client::new(client_options(&current.gateway, Some(fresh.token.clone())))),
                token: Some(fresh.token),
                ..current
            }
        } else {
            SignIn::new(
                &fresh.gateway,
                Some(fresh.token),
                SessionScope::from(format!("{}|{}", fresh.gateway, fresh.org.unwrap_or_default())),
            )
        };
        let Ok(mut sign_in) = self.sign_in.write() else {
            return false;
        };
        *sign_in = next;
        drop(sign_in);
        if let Some(tools) = self.app_tools()
            && let Some(relay) = &tools.relay
        {
            relay.credentials_changed();
        }
        true
    }
}

impl Host for HeadlessHost {
    /// Hands it to the connected app's windows ([`crate::app_relay::AppRelay::window`]). On a server or a cloud
    /// machine, the app runs it for the sessions and projects it knows there (`machines/window_ids.rs` in the
    /// desktop), and refuses any other. A server with no app connected says so.
    fn window(
        &self,
        call: nexus_workbench::app_actions::WindowCall,
    ) -> Result<Value, nexus_workbench::linked::OrchError> {
        use nexus_workbench::app_actions::window;
        let relay = self.app_tools().and_then(|tools| tools.relay.clone());
        match relay {
            Some(relay) if !self.on_server || relay.app_connected() => relay.window(call, &self.scope()),
            _ if self.on_server => Err(window::app_away()),
            _ => Err(window::unavailable()),
        }
    }

    fn tool_path(&self) -> String {
        agent_env(&self.shell).remove("PATH").unwrap_or_default()
    }

    fn local_providers_opt_in(&self) -> &LocalProvidersOptIn {
        &self.local_providers_opt_in
    }

    fn shows_account_free_sessions(&self) -> bool {
        !self.on_server && self.local_providers_opt_in.enabled()
    }

    fn saved_server_models(&self, provider: &nexus_workbench::provider::InstanceId) -> Result<Vec<String>, String> {
        nexus_desktop_core::provider_settings::saved_server_models(provider)
    }

    fn while_saved_provider_allowed(&self, action: &mut dyn FnMut()) -> Result<(), String> {
        let sign_in = self.sign_in.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        sign_in.check_saved_provider(self.on_server)?;
        action();
        Ok(())
    }

    fn computer_choices(
        &self,
        agents: Vec<SessionAgent>,
        claude_account: Option<PathBuf>,
    ) -> BoxFuture<'static, Result<nexus_workbench::computer::settings::NativeChoices, String>> {
        let profiles = claude_account
            .into_iter()
            .map(|dir| (SessionAgent::Claude, dir))
            .collect();
        self.computer_choices_by_account(agents, profiles)
    }

    fn computer_choices_by_account(
        &self,
        agents: Vec<SessionAgent>,
        profiles: nexus_workbench::computer::settings::AccountProfiles,
    ) -> BoxFuture<'static, Result<nexus_workbench::computer::settings::NativeChoices, String>> {
        let client = self.client();
        let shell = self.shell.clone();
        Box::pin(async move {
            let env = agent_env(&shell);
            let infos = tokio::task::spawn_blocking({
                let env = env.clone();
                move || {
                    agents
                        .into_iter()
                        .map(|agent| {
                            if agent == SessionAgent::Nexus {
                                return nexus_runtime::info(&nexus_runtime::select(&env));
                            }
                            let path = find(agent, &shell);
                            AgentInfo {
                                agent,
                                path: path.map(|p| p.to_string_lossy().into_owned()),
                                version: None,
                                models: None,
                                problem: None,
                            }
                        })
                        .collect()
                }
            })
            .await
            .map_err(|_| "Could not inspect the installed agents.")?;
            nexus_workbench::computer::settings::native_choices_by_account(client, infos, env, profiles).await
        })
    }
    fn session_sync(&self) -> Option<Arc<dyn nexus_workbench::session_sync::Backend>> {
        self.sync.current().or_else(|| {
            let current = self.current();
            self.local_sync
                .current(current.client, current.scope.as_str(), current.token.as_deref()?)
        })
    }
    fn session_choice_identity(&self) -> Option<String> {
        self.current()
            .token
            .as_deref()
            .map(nexus_workbench::session_choice::sign_in_identity)
    }
    /// The app's own probe ([`crate::local::set_plans`]), off the async threads: it starts each agent to ask. None set
    /// (a server): no readings.
    fn plans(&self) -> BoxFuture<'static, Vec<nexus_workbench::plans::PlanUsage>> {
        let probe = crate::local::plans();
        let cache = self.plans_cache.clone();
        Box::pin(async move {
            let Some(probe) = probe else {
                return Vec::new();
            };
            let readings = tokio::task::spawn_blocking(move || probe()).await.unwrap_or_default();
            if !readings.is_empty()
                && let Ok(mut held) = cache.write()
            {
                *held = Some((Instant::now(), readings.clone()));
            }
            readings
        })
    }
    /// Every signed-in person, unless they turned it off in their global git config.
    fn marks_commits(&self) -> BoxFuture<'static, bool> {
        let signed_in = self.client().is_some();
        Box::pin(async move {
            signed_in
                && tokio::task::spawn_blocking(commit_trailer::enabled)
                    .await
                    .unwrap_or(false)
        })
    }
    /// Gateway with this host's sign-in, for the bot tools: none while signed out.
    fn bots_gateway(&self) -> Option<nexus_client::Client> {
        self.client()
    }
    /// Gateway's session routes with this host's sign-in, read at each call: none while signed out. On a cloud
    /// machine, the owner key of its session, never the machine's token ([`crate::owner_key`]).
    fn cloud_sessions(&self) -> Option<Arc<dyn nexus_workbench::linked::cloud::CloudSessions>> {
        use nexus_workbench::linked::cloud::{CloudSessions, GatewaySessions};
        let machine = self.client()?;
        let sessions: Arc<dyn CloudSessions> = match self.runners.get().filter(|runners| runners.is_cloud_machine()) {
            Some(runners) => Arc::new(crate::owner_key::OwnerSessions {
                keys: self.owner_keys.clone(),
                machine,
                gateway: self.current().gateway,
                runners: runners.clone(),
                secrets: self.history_secrets.clone(),
            }),
            None => Arc::new(GatewaySessions::new(machine)),
        };
        Some(match self.upload_secrets() {
            Some(secrets) => Arc::new(CloudChildren(sessions, secrets)),
            None => sessions,
        })
    }
    /// Gateway's routes for the local children this computer runs, with the same sign-in: none while signed out.
    fn local_children(&self) -> Option<Arc<dyn nexus_workbench::linked::local_child::LocalChildren>> {
        let children = nexus_workbench::linked::local_child::GatewayLocalChildren::new(self.client()?);
        Some(match self.upload_secrets() {
            Some(secrets) => Arc::new(LocalChildren(Arc::new(children), secrets)),
            None => Arc::new(children),
        })
    }
    /// The app's own switch ([`crate::local::set_antigravity_sandbox`]): on, agy runs with `--sandbox` here too.
    fn antigravity_sandbox(&self) -> bool {
        crate::local::antigravity_sandbox()
    }
    fn opencode_allow_mcp_reads(&self) -> bool {
        self.app_tools().is_some_and(|tools| tools.opencode_allow_mcp_reads())
    }

    fn opencode_mcp_reads_configurable(&self) -> bool {
        self.cloud_tools.get().is_none()
    }

    fn remember_app_tool_credential(&self, agent: SessionAgent, credential: &str) {
        if agent == SessionAgent::Opencode
            && self.cloud_tools.get().is_some()
            && let Some(secrets) = self.history_secrets()
        {
            secrets.remember([credential]);
        }
    }

    fn ensure_prices(&self) -> BoxFuture<'static, ()> {
        let (client, known) = (self.client(), self.prices.clone());
        Box::pin(async move {
            let Some(client) = client else { return };
            let catalog = load_catalog(&client).await;
            if !catalog.is_empty()
                && let Ok(mut held) = known.write()
            {
                *held = catalog;
            }
        })
    }

    fn agent_context(&self, _agent: SessionAgent) -> BoxFuture<'static, Option<String>> {
        // On a cloud machine, the person's instructions and skills from their account (`crate::agent_context`); a
        // host with no `cloud.json` asks nothing.
        let data = self.data.clone();
        Box::pin(async move {
            let home = std::env::var_os("HOME").map(PathBuf::from)?;
            let places = crate::provision::Places::new(data.clone(), home);
            crate::agent_context::refresh(&data, places, now_ms()).await.notice()
        })
    }

    fn launch(&self, request: LaunchRequest) -> BoxFuture<'static, Result<Launch, String>> {
        if let Err(reason) = nexus_workbench::local_acp::require_builtin(request.agent) {
            return Box::pin(async move { Err(reason) });
        }
        // A wake writes a fresh token: this launch uses it at once, not on the next heartbeat.
        self.reload_credentials();
        let sign_in = self.current();
        let data = self.data.clone();
        let known_prices = self.prices.clone();
        let plans_cache = self.plans_cache.clone();
        let files = self.files.clone();
        let history_secrets = self.history_secrets.clone();
        let app_tools = self.app_tools();
        let cloud_tools = self.cloud_tools.get().cloned();
        let shell = self.shell.clone();
        let runners = self.runners.get().cloned();
        let on_server = self.on_server;
        let program_override = self.program_override.get().cloned();
        let owner_sign_in = self.sign_in.clone();
        let local_providers_opt_in = self.local_providers_opt_in.clone();
        let cloud_machine = cloud_tools.is_some() || runners.as_ref().is_some_and(|runners| runners.is_cloud_machine());
        let empty_cli_config = (self.empty_cli_config && !cloud_machine).then(|| self.data.join(agent_cli_config::DIR));
        let agent_kind = request.agent;
        let plan_sign_in_wait = self.plan_sign_in_wait;
        let device_sign_in_wait = self.device_sign_in_wait;
        let plan_sign_in_env = self.plan_sign_in_env.clone();
        let launched = async move {
            let local = sign_in.local_launch(&request, on_server, &local_providers_opt_in);
            let SignIn {
                client,
                gateway,
                token,
                scope,
                local_account_pending,
            } = sign_in;
            let agent = label(request.agent);
            if request.provider.is_some() && local.is_none() {
                return Err(nexus_workbench::provider::saved_provider_refusal(
                    client.is_some() || token.is_some() || local_account_pending,
                ));
            }
            let behavior = nexus_workbench::harness::harness(request.agent);
            let local_only = behavior.session_features().local_only;
            if local_only && on_server {
                return Err(format!(
                    "{agent} sessions must start on this computer in Nexus Desktop."
                ));
            }
            if let Some(local) = local {
                if let Some(refused) = files.launch_refusal(request.agent, request.via) {
                    return Err(refused);
                }
                let entry = request
                    .agent
                    .coding()
                    .expect("the local launch gate checked the agent")
                    .entry();
                let program = program_override
                    .or_else(|| find(request.agent, &shell))
                    .ok_or_else(|| {
                        format!(
                            "{agent} is not installed on this machine. Install it with `{}`, then try again.",
                            entry.install.command,
                        )
                    })?;
                let env = agent_env(&shell);
                return match local {
                    LocalLaunch::SavedProvider(providers) => {
                        let check_owner = || {
                            owner_sign_in
                                .read()
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .check_saved_provider(on_server)
                        };
                        crate::app_relay::launch_saved_provider(
                            providers,
                            &request,
                            program,
                            env,
                            app_tools.as_deref(),
                            &files,
                            &check_owner,
                        )
                        .await
                    }
                    LocalLaunch::Subscription(admission) => {
                        nexus_workbench::agent_launch::local_subscription(admission, &request, program, env, |launch| {
                            if let Some(tools) = app_tools {
                                tools.configure_local(launch, request.agent);
                            }
                        })
                        .await
                    }
                };
            }
            if (client.is_some() || local_account_pending) && request.scope.is_local() {
                return Err("This session can only use a local subscription.".into());
            }
            let (Some(client), Some(token)) = (client, token) else {
                return Err(format!(
                    "This machine is not signed in to Nexus, so {agent} can't start here. Sign it in from Remote \
                     servers in the Nexus app's settings, or run `{} login` on it.",
                    host_binary()
                ));
            };
            if let Some(secrets) = &history_secrets {
                secrets.remember([token.as_str()]);
            }
            if request.scope != scope {
                return Err(format!(
                    "This session belongs to another organization than the one this machine is signed in to, so \
                     {agent} won't start on its sign-in."
                ));
            }
            if let Some(refused) = files.launch_refusal(request.agent, request.via) {
                return Err(refused);
            }
            // A plan launch on a cloud machine never starts signed out: it waits for the app's `agent.env`, then is
            // refused with what to do. Runs paid by Nexus do not wait.
            if request.via == Via::Subscription && request.account_dir.is_none() {
                let own = plan_sign_in_env.unwrap_or_else(|| agent_env(&shell));
                let lacks = || files.lacks_plan_sign_in(request.agent, request.via, true, &own);
                let started = Instant::now();
                while lacks() {
                    if started.elapsed() >= plan_sign_in_wait {
                        return Err(AgentFiles::no_plan_sign_in(request.agent));
                    }
                    tokio::time::sleep(PLAN_SIGN_IN_POLL).await;
                }
                // Codex on the plan signs in on the machine itself, with the code the app shows: it waits for that.
                while files.lacks_device_sign_in(request.agent, request.via, &own) {
                    if started.elapsed() >= device_sign_in_wait {
                        return Err(AgentFiles::no_device_sign_in(request.agent));
                    }
                    tokio::time::sleep(PLAN_SIGN_IN_POLL).await;
                }
            }
            // A token account's sign-in is on the machine already (the app sends it with the pick), or the launch is
            // refused: never on another account, never signed out.
            let account_token = match request.account_dir.as_deref().filter(|dir| accounts::is_token_dir(dir)) {
                Some(dir) => Some(
                    files
                        .plan_account_token(request.agent, dir)
                        .ok_or_else(|| AgentFiles::no_plan_sign_in(request.agent))?,
                ),
                None => None,
            };
            // Inside a native session, the agent starts only while this machine holds the session, with its fence in the
            // environment for the Nexus MCP server's connector changes.
            let fence = match &runners {
                Some(runners) => runners.fence_for(&client, &request.thread_id).await?,
                None => None,
            };
            // The cloud session the agent runs in, when this host knows it: its tools key names it.
            let cloud_session = fence.as_ref().map(|fence| fence.session());
            let fence_env = fence.map(|fence| fence.env()).unwrap_or_default();
            let cloud = cloud_tools.is_some() || runners.as_ref().is_some_and(|runners| runners.is_cloud_machine());
            if request.agent == SessionAgent::Nexus {
                // Checked at every start, never from a cache: a `nexus` installed or replaced since counts now.
                let mut env = agent_env(&shell);
                if !on_server
                    && (request.memory_sharing == nexus_agent_memory::Sharing::Off
                        || nexus_agent_memory::Store::local()
                            .and_then(|store| store.enabled())
                            .unwrap_or(false))
                {
                    env.insert(
                        nexus_agent_memory::tools::AGENT_ENV.into(),
                        request.agent.as_str().into(),
                    );
                    env.insert(
                        nexus_agent_memory::tools::SHARING_ENV.into(),
                        request.memory_sharing.as_str().into(),
                    );
                }
                // Every signed-in person's commits name Nexus as a co-author, unless they turned it off. The switch
                // is a `git config` run: read on a blocking thread, as `marks_commits` does.
                let probe = env.clone();
                if tokio::task::spawn_blocking(move || commit_trailer::enabled_in(&probe))
                    .await
                    .unwrap_or(false)
                {
                    commit_trailer::add(&mut env, Surface::Desktop);
                }
                env.extend(fence_env.iter().cloned());
                // On a cloud machine, the project's secrets for the run, asked of Nexus now: none elsewhere.
                project_secrets_into(&data, agent, &mut env).await?;
                // The agent's tools key where Gateway offers one; the host's own key otherwise. On a cloud machine
                // the agent never runs on the machine's key: no tools key, no launch.
                let policy = if cloud {
                    SessionKeyPolicy::CloudMachine
                } else {
                    SessionKeyPolicy::Local
                };
                let tools = agent_tools_key_for(&client, request.agent, cloud_session.as_deref(), policy).await?;
                let tools_token = tools.as_deref().unwrap_or(&token);
                if let Some(secrets) = &history_secrets {
                    secrets.remember(tools.as_deref());
                }
                // The `nexus` its own shell commands run, signed in as the agent is.
                files.nexus_cli(&gateway, tools_token, &mut env);
                if let Some(secrets) = &history_secrets {
                    secrets.remember_agent_env(&env);
                }
                let runtime = tokio::task::spawn_blocking({
                    let env = env.clone();
                    move || nexus_runtime::select(&env)
                })
                .await
                .map_err(|e| e.to_string())?;
                let Some(program) = runtime.ready() else {
                    return Err(nexus_runtime::refusal(
                        &runtime,
                        &nexus_runtime::install_there(&gateway),
                    ));
                };
                return nexus_workbench::nexus::launch(&request, program.to_path_buf(), env, &gateway, tools_token);
            }
            let Some(client_agent) = request.agent.coding() else {
                return Err(format!("{agent} cannot start here."));
            };
            let Some(program) = program_override.or_else(|| find(request.agent, &shell)) else {
                return Err(format!(
                    "{agent} is not installed on this machine. Install it with `{}`, then try again.",
                    client_agent.entry().install.command
                ));
            };
            // An agent that takes its Settings servers through ACP gets them through the launcher.
            let in_session_mcp = nexus_workbench::mcp_servers::in_session(request.agent);
            let offers_tools = behavior.app_tools().offered() || in_session_mcp;
            let launch_env = agent_env(&shell);
            let launch_home = launch_env.get("HOME").cloned();
            let auto =
                if agents::is_auto_name(request.model.as_deref()) && client_agent.entry().billing.gateway.is_some() {
                    let plan_limits = if request.via == Via::Subscription {
                        let cached = plans_cache.read().ok().and_then(|held| {
                            let (at, readings) = held.as_ref()?;
                            (at.elapsed() < PLANS_CACHE_TTL).then(|| readings.clone())
                        });
                        let readings = match cached {
                            Some(readings) => readings,
                            None => match crate::local::plans() {
                                Some(probe) => {
                                    let fresh = tokio::task::spawn_blocking(move || probe()).await.unwrap_or_default();
                                    if !fresh.is_empty()
                                        && let Ok(mut held) = plans_cache.write()
                                    {
                                        *held = Some((Instant::now(), fresh.clone()));
                                    }
                                    fresh
                                }
                                None => Vec::new(),
                            },
                        };
                        let account = request
                            .account_dir
                            .as_deref()
                            .and_then(Path::file_name)
                            .map(|name| name.to_string_lossy().into_owned());
                        readings
                            .into_iter()
                            .find(|plan| plan.agent == request.agent && plan.account == account && plan.error.is_none())
                            .map(|plan| plan.limits)
                    } else {
                        None
                    };
                    Some(AutoContext {
                        prices: Some(&known_prices),
                        installed: Vec::new(),
                        plan_limits,
                        now_ms: now_ms(),
                    })
                } else {
                    None
                };
            let start = Start {
                client: &client,
                gateway: &gateway,
                token: &token,
                data: &data,
                program: &program,
                request: &request,
                launch_env,
                launch_home: launch_home.as_deref(),
                auto,
                prices: &known_prices,
            };
            // On a cloud machine, the agent's `nexus` CLI and the built-in tools run on the agent's tools key where Gateway
            // offers one: the machine's own key otherwise. The built-in server still makes the session's connector link
            // with the machine's key, which it reads from the host's credentials (`nexus_client::machine_key`). With the
            // app's tools (the app's service, a person's own server), the built-in server runs on it too, and the tools
            // key makes its own connector link.
            let app_builtin = offers_tools && app_tools.as_ref().is_some_and(|tools| tools.relay.is_some());
            let tools = if cloud_tools.is_some() || app_builtin {
                agent_tools_key_for(
                    &client,
                    request.agent,
                    cloud_session.as_deref(),
                    SessionKeyPolicy::Local,
                )
                .await?
            } else {
                None
            };
            if let Some(secrets) = &history_secrets {
                secrets.remember(tools.as_deref());
            }
            let (tools_key, tools_token) = (tools.as_deref(), tools.as_deref().unwrap_or(&token));
            let machine_client = &client;
            let (request, gateway, token, data, history_secrets) = (
                &request,
                gateway.as_str(),
                token.as_str(),
                data.as_path(),
                history_secrets.as_ref(),
            );
            let configure = move |session_id: String, mut args: Vec<String>| async move {
                let mut env = agent_env(&shell);
                // A memory server the person configured themselves inherits the session's mode too.
                env.insert(
                    nexus_agent_memory::tools::SHARING_ENV.into(),
                    request.memory_sharing.as_str().into(),
                );
                if let Some(dir) = accounts::config_dir(request.account_dir.as_deref())
                    && let Some(variable) = accounts::account_variable(request.agent)
                {
                    env.insert(variable.into(), dir.to_string_lossy().into_owned());
                }
                // Agents that inherit the fence need it before the files so Codex can pass it to its MCP servers.
                if !nexus_workbench::mcp_servers::launcher_strips_fence(request.agent) {
                    env.extend(fence_env.iter().cloned());
                }
                // The person's tokens and tools for this machine, read now: a token replaced since the last session applies.
                // An extra Claude account signs in with its own folder, so it gets no token ([`AgentFiles::apply`]).
                // A token account gets its own.
                files.apply(
                    request.agent,
                    request.via,
                    request.account_dir.is_none(),
                    &mut args,
                    &mut env,
                );
                if let Some((variable, token)) = account_token {
                    env.insert(variable.into(), token);
                }
                // On a cloud machine, the project's secrets for the run, after the person's own files: theirs win.
                project_secrets_into(data, agent, &mut env).await?;
                files.nexus_cli(gateway, tools_token, &mut env);
                // The skills this machine wrote for the session, recorded against its agent session.
                if cloud {
                    crate::agent_context::record_loads(machine_client, data, request.agent.as_str(), &session_id).await;
                }
                // The desktop app's service: the built-in Nexus server and Settings' servers, as the app's own agents get them.
                let mut app_names = Vec::new();
                let mut session_mcp = nexus_workbench::mcp_servers::SessionMcp::default();
                if let Some(tools) = app_tools.as_ref().filter(|_| offers_tools) {
                    let launched = tools.launch(
                        request.agent,
                        &request.thread_id,
                        request.scope.as_str(),
                        &session_id,
                        gateway,
                        token,
                        tools_key,
                        request.memory_sharing,
                        &fence_env,
                    );
                    args.splice(0..0, launched.args);
                    nexus_workbench::mcp_servers::install_run_env(&mut env, launched.env);
                    app_names = launched.names;
                    session_mcp = launched.session;
                } else if let Some(source) = cloud_tools.as_ref().filter(|_| offers_tools) {
                    // A cloud machine: the Gateway tools alone, with no app socket, so they work from any device.
                    let launched = crate::cloud_tools::launch(
                        request.agent,
                        &source.host,
                        data,
                        &request.thread_id,
                        gateway,
                        tools_token,
                        &files.mcp_names(),
                        &fence_env,
                        |servers| {
                            let launcher = source.launcher.as_ref()?;
                            let identity = nexus_workbench::session_choice::sign_in_identity(token);
                            let credential = launcher.grant_launch(
                                &request.thread_id,
                                request.scope.as_str(),
                                &session_id,
                                &identity,
                                servers,
                            );
                            if let Some(secrets) = history_secrets {
                                secrets.remember([credential.as_str()]);
                            }
                            Some((launcher.address().to_string(), credential))
                        },
                    );
                    args.splice(0..0, launched.args);
                    env.extend(launched.env);
                    app_names = launched.names;
                    session_mcp = launched.session;
                } else if !cloud {
                    nexus_workbench::mcp_servers::install_run_env(&mut env, Vec::new());
                }
                // An agent that takes its servers in its session gets only the launched ones: not `mcp.json`'s, and not
                // the remote servers it skipped.
                let configured_mcp = (request.agent != SessionAgent::Nexus && offers_tools)
                    .then(|| {
                        if in_session_mcp {
                            return session_mcp.names();
                        }
                        let mut names = app_names;
                        names.extend(files.mcp_names());
                        names
                    })
                    .filter(|names| !names.is_empty());
                Ok(HostSetup {
                    args,
                    env,
                    configured_mcp,
                    session_mcp,
                })
            };
            let placement = if cloud {
                Placement::Cloud { configure }
            } else {
                Placement::Headless { configure }
            };
            start
                .run(placement, |agent_token, env| {
                    if let Some(secrets) = history_secrets {
                        secrets.remember(agent_token.session());
                        secrets.remember_agent_env(env);
                    }
                })
                .await
        };
        Box::pin(async move {
            let mut launch = launched.await?;
            // With the switch on, an agent's `nexus` does not use a sign-in saved on this computer; Nexus's own agent
            // takes its conversation along, a file copy, so off the async workers.
            if let Some(dir) = empty_cli_config {
                launch = tokio::task::spawn_blocking(move || {
                    let spawn = &mut launch.spawn;
                    agent_cli_config::apply(&mut spawn.env, &spawn.args, agent_kind, Some(&dir));
                    launch
                })
                .await
                .map_err(|e| e.to_string())?;
            }
            Ok(launch)
        })
    }

    fn end_local_run(&self, run: &str) {
        if let Some(relay) = self.app_tools().and_then(|tools| tools.relay.clone()) {
            relay.end_local_run(run);
        }
    }

    fn ended(&self, nexus_session: String, end: ProcessEnd) -> BoxFuture<'static, bool> {
        if let Some(relay) = self.app_tools.get().and_then(|tools| tools.relay.as_ref()) {
            relay.end_run(&nexus_session);
        }
        if let Some(launcher) = self.cloud_tools.get().and_then(|source| source.launcher.as_ref()) {
            launcher.end_run(&nexus_session);
        }
        let client = self.client();
        Box::pin(async move {
            // Not signed in: no session was opened through this host's token, so there is nothing to end.
            let Some(client) = client else {
                return true;
            };
            let path = format!("/v1/agents/sessions/{}/end", nexus_client::url::enc(&nexus_session));
            let exit_code = if (0..=255).contains(&end.exit_code) {
                end.exit_code
            } else {
                1
            };
            let body = json!({ "exitCode": exit_code, "durationMs": end.duration_ms, "signal": end.signal });
            match client.post(&path, body).await {
                Ok(_) => true,
                Err(error) => {
                    eprintln!("nexus-host: could not end agent session {nexus_session}: {error}");
                    end_refused(&error)
                }
            }
        })
    }

    fn price(&self, model: &str, usage: &Usage) -> Option<f64> {
        let catalog = self.prices.read().ok()?;
        let prices = &catalog.prices;
        let key = model_key(model);
        let (input, output) = prices.get(&key).copied().or_else(|| {
            prices
                .iter()
                .filter(|(id, _)| key.starts_with(id.as_str()))
                .max_by_key(|(id, _)| id.len())
                .map(|(_, price)| *price)
        })?;
        Some(list_price(input, output, usage))
    }

    fn top_price(&self, usage: &Usage) -> Option<f64> {
        let catalog = self.prices.read().ok()?;
        let prices = &catalog.prices;
        // The highest input and the highest output price, each of any model: never below what the call cost.
        let input = prices.values().map(|(input, _)| *input).reduce(f64::max)?;
        let output = prices.values().map(|(_, output)| *output).reduce(f64::max)?;
        Some(list_price(input, output, usage))
    }

    fn emit(&self, emit: Emit) {
        self.hub.publish(&emit);
    }
}

/// What the shared commands need from this machine.
pub struct HeadlessMachine {
    pub home: PathBuf,
    /// Asked for its Gateway client at each call: the desktop app's service is signed in after it starts.
    pub host: Arc<HeadlessHost>,
}

impl Machine for HeadlessMachine {
    fn tool_path(&self) -> String {
        agent_env(&self.host.shell).remove("PATH").unwrap_or_default()
    }

    fn home(&self) -> Result<PathBuf, String> {
        Ok(self.home.clone())
    }

    fn agent(&self, agent: SessionAgent) -> AgentInfo {
        if agent == SessionAgent::Nexus {
            return nexus_runtime::info(&nexus_runtime::select(&agent_env(&self.host.shell)));
        }
        let path = find(agent, &self.host.shell);
        let version = path.as_deref().and_then(|path| version(path, &self.host.shell));
        AgentInfo {
            agent,
            path: path.map(|p| p.to_string_lossy().to_string()),
            version,
            models: None,
            problem: None,
        }
    }

    fn subscriptions_allowed(&self) -> BoxFuture<'static, bool> {
        let client = self.host.client();
        Box::pin(async move {
            match client {
                Some(client) => subscriptions_allowed(&client).await.unwrap_or(false),
                None => false,
            }
        })
    }

    fn subscriptions_check(&self) -> BoxFuture<'static, Result<bool, String>> {
        let client = self.host.client();
        Box::pin(async move {
            match client {
                Some(client) => subscription_answer(client.get(nexus_client::team::ORG_SETTINGS).await),
                None => Err(format!(
                    "This machine is not signed in to Nexus, so it can't check whether your organization allows \
                     subscription plans. Sign it in from Remote servers in the Nexus app's settings, or run `{} \
                     login` on it.",
                    host_binary()
                )),
            }
        })
    }

    fn switch_refusal(&self, target: &nexus_workbench::agent_switch::AgentSwitch) -> Option<String> {
        self.host.files.switch_refusal(target, &self.host.sign_in_env())
    }
}

/// "Try again in N seconds", in the singular for one.
fn try_again_in(seconds: u64) -> String {
    match seconds {
        1 => "Try again in 1 second.".into(),
        _ => format!("Try again in {seconds} seconds."),
    }
}

/// Gateway's answer to the organization's settings as the subscription policy. Only a read answer is the policy: a
/// rate limit (429) says to try again, with its wait when Gateway gave one, and any other failure says the check
/// failed. Neither reads as plans turned off.
fn subscription_answer(answer: Result<serde_json::Value, nexus_client::Error>) -> Result<bool, String> {
    match answer {
        Ok(settings) => settings
            .get("agentSubscriptions")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| {
                "Could not check whether your organization allows subscription plans: Nexus Gateway's answer has \
                 no agentSubscriptions setting. Try again."
                    .into()
            }),
        Err(nexus_client::Error::Core(core)) if core.status == 429 => Err(match core.interval {
            Some(seconds) if seconds > 0.0 => format!(
                "Nexus Gateway's rate limit refused the subscription check. {}",
                try_again_in(seconds.ceil() as u64)
            ),
            _ => "Nexus Gateway's rate limit refused the subscription check. Try again shortly.".into(),
        }),
        Err(error) => Err(format!(
            "Could not check whether your organization allows subscription plans: {error}. Try again."
        )),
    }
}

/// This host's binary as a person types it on the machine. The app installs it in a versioned folder that is not on
/// `PATH` (`~/.nexus/host/<version>/nexus-host`), so a bare `nexus-host` is not found there.
fn host_binary() -> String {
    let Ok(path) = std::env::current_exe() else {
        return "nexus-host".into();
    };
    let path = path.display().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&format!("{home}/")) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path,
    }
}

#[cfg(test)]
#[path = "gateway_tools_key_tests.rs"]
mod tools_key_tests;

// These start a fake agent: a shell script (`write_fake_script`), Unix only.
#[cfg(all(test, unix))]
#[path = "gateway_plan_sign_in_tests.rs"]
mod plan_sign_in_tests;

#[cfg(all(test, unix))]
#[path = "gateway_cli_config_tests.rs"]
mod cli_config_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(status: u16, interval: Option<f64>) -> Result<serde_json::Value, nexus_client::Error> {
        Err(nexus_client::CoreError {
            status,
            message: "more than 600 requests a minute".into(),
            code: None,
            interval,
            details: None,
        }
        .into())
    }

    #[test]
    fn a_rate_limited_subscription_check_says_to_try_again_and_not_that_plans_are_off() {
        let shortly = subscription_answer(refused(429, None)).expect_err("a 429 is not the policy");
        assert_eq!(
            shortly,
            "Nexus Gateway's rate limit refused the subscription check. Try again shortly."
        );
        let waited = subscription_answer(refused(429, Some(12.0))).expect_err("a 429 is not the policy");
        assert!(waited.ends_with("Try again in 12 seconds."), "{waited}");
    }

    #[test]
    fn a_one_second_wait_reads_in_the_singular() {
        let waited = subscription_answer(refused(429, Some(1.0))).expect_err("a 429 is not the policy");
        assert_eq!(
            waited,
            "Nexus Gateway's rate limit refused the subscription check. Try again in 1 second."
        );
        let rounded = subscription_answer(refused(429, Some(0.4))).expect_err("a 429 is not the policy");
        assert!(rounded.ends_with("Try again in 1 second."), "{rounded}");
    }

    #[tokio::test]
    async fn a_signed_out_host_says_to_sign_in_and_not_that_plans_are_off() {
        let machine = HeadlessMachine {
            home: std::env::temp_dir(),
            host: Arc::new(HeadlessHost::new(
                None,
                std::env::temp_dir(),
                Hub::new(),
                Shell::sh(),
                true,
                LocalProvidersOptIn::Disabled,
            )),
        };
        let error = machine
            .subscriptions_check()
            .await
            .expect_err("no sign-in is not the policy");
        assert!(error.starts_with("This machine is not signed in to Nexus"), "{error}");
        assert!(error.contains("login"), "{error}");
        assert!(!error.contains("turned off"), "{error}");
    }

    #[test]
    fn a_failed_subscription_check_says_the_check_failed_and_not_that_plans_are_off() {
        for answer in [
            refused(502, None),
            refused(503, None),
            Err(nexus_client::Error::Transport(nexus_client::Transport::Timeout)),
            Ok(serde_json::json!({})),
        ] {
            let error = subscription_answer(answer).expect_err("a failed read is not the policy");
            assert!(
                error.starts_with("Could not check whether your organization allows subscription plans"),
                "{error}"
            );
            assert!(!error.contains("turned off"), "{error}");
        }
    }

    #[test]
    fn the_organizations_subscription_answer_reads_as_before() {
        let answer = |allowed: bool| subscription_answer(Ok(serde_json::json!({ "agentSubscriptions": allowed })));
        assert_eq!(answer(false), Ok(false));
        assert_eq!(answer(true), Ok(true));
    }

    #[cfg(unix)]
    #[test]
    fn resume_hook_runs_with_a_plan_only_file_without_its_sign_in() {
        let dir = tempfile::tempdir().expect("create resume test directory");
        let host = HeadlessHost::new(
            None,
            dir.path().to_path_buf(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        assert!(host.resume_env().is_none());
        nexus_client::config::write_private(&dir.path().join("agent.env"), b"CLAUDE_CODE_OAUTH_TOKEN=fake-plan\n")
            .expect("write plan-only agent.env");
        let env = host.resume_env().expect("a plan sign-in makes resume ready");
        let hooks = dir.path().join(".agents");
        std::fs::create_dir(&hooks).expect("create hook directory");
        process::write_fake_script(
            &hooks.join("resume"),
            "#!/bin/sh\ntest -z \"${CLAUDE_CODE_OAUTH_TOKEN+x}\" && : > ran\n",
        );
        nexus_workbench::clone::run_agents_resume(
            dir.path(),
            dir.path(),
            &env,
            &nexus_workbench::project_env::Secrets::default(),
            Duration::from_secs(10),
        )
        .expect("run resume without the plan key");
        assert!(dir.path().join("ran").exists());
    }

    #[test]
    fn local_launch_keeps_subscriptions_with_a_sign_in_and_keeps_providers_signed_out() {
        nexus_client::install_tls();
        let mut request = LaunchRequest {
            thread_id: "t".into(),
            agent: SessionAgent::Claude,
            cwd: std::env::temp_dir(),
            model: None,
            via: Via::Subscription,
            required_payer: None,
            provider: None,
            account_dir: None,
            args: Vec::new(),
            scope: SessionScope::Local,
            prompt_counts: None,
            memory_sharing: Default::default(),
        };
        let mode = LocalProvidersOptIn::Enabled(nexus_workbench::provider::LocalProviders {
            keys: Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys),
        });
        let mut auth = SignIn::new("", None, SessionScope::Local);
        assert!(auth.local_launch(&request, false, &mode).is_some());
        assert!(
            auth.local_launch(&request, false, &LocalProvidersOptIn::Disabled)
                .is_none()
        );
        assert!(auth.local_launch(&request, true, &mode).is_none());
        auth.client = Some(Client::new(ClientOptions::new("https://gateway.invalid")));
        assert!(auth.local_launch(&request, false, &mode).is_none());
        auth.client = None;
        auth.token = Some("saved-token".into());
        assert!(auth.local_launch(&request, false, &mode).is_none());
        auth.token = None;
        request.scope = "gateway|org".into();
        assert!(auth.local_launch(&request, false, &mode).is_none());
        request.scope = SessionScope::Local;
        request.via = Via::Nexus;
        assert!(auth.local_launch(&request, false, &mode).is_none());
        request.via = Via::Subscription;
        auth.local_account_pending = true;
        assert!(matches!(
            auth.local_launch(&request, false, &mode),
            Some(LocalLaunch::Subscription(_))
        ));
        request.provider = Some(nexus_workbench::provider::InstanceId::new("key:test".into()));
        assert!(auth.local_launch(&request, false, &mode).is_none());
        auth.local_account_pending = false;
        assert!(matches!(
            auth.local_launch(&request, false, &mode),
            Some(LocalLaunch::SavedProvider(_))
        ));
        request.provider = None;
        let auth = SignIn::new("https://gateway.invalid", Some("test-key".into()), "gateway|org".into());
        request.via = Via::Subscription;
        assert!(auth.local_launch(&request, false, &mode).is_some());
        assert!(auth.local_launch(&request, true, &mode).is_none());
        request.provider = Some(nexus_workbench::provider::InstanceId::new("key:test".into()));
        assert!(auth.local_launch(&request, false, &mode).is_none());
    }

    /// The app's service reads the plans with the probe the app's binary set, so its rotation sees signed-out
    /// accounts and limits.
    #[tokio::test]
    async fn the_apps_service_reads_plans_with_the_apps_probe() {
        use nexus_workbench::plans::PlanUsage;
        let reading = PlanUsage::signed_out(SessionAgent::Claude, Some("a_1".into()));
        let handed = reading.clone();
        crate::local::set_plans(Arc::new(move || vec![handed.clone()]));
        let host = HeadlessHost::new(
            None,
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            false,
            LocalProvidersOptIn::Disabled,
        );
        assert_eq!(host.plans().await, vec![reading]);
    }

    #[test]
    fn prices_by_the_agents_names() {
        let host = HeadlessHost::new(
            None,
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        if let Ok(mut catalog) = host.prices.write() {
            catalog
                .prices
                .insert(model_key("anthropic/claude-haiku-4.5"), (1.0, 5.0));
        }
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            ..Usage::default()
        };
        assert_eq!(host.price("claude-haiku-4-5-20251001", &usage), Some(6.0));
        assert_eq!(host.price("gpt-5", &usage), None);
    }

    /// A call no list price covers counts at the catalog's highest input and output prices; with no catalog, at none.
    #[test]
    fn the_top_price_is_the_catalogs_highest() {
        let host = HeadlessHost::new(
            None,
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            ..Usage::default()
        };
        assert_eq!(host.top_price(&usage), None);
        if let Ok(mut catalog) = host.prices.write() {
            let prices = &mut catalog.prices;
            prices.insert(model_key("anthropic/claude-haiku-4.5"), (1.0, 5.0));
            prices.insert(model_key("anthropic/claude-opus-4.5"), (5.0, 25.0));
            prices.insert(model_key("openai/odd"), (6.0, 2.0));
        }
        assert_eq!(host.top_price(&usage), Some(31.0));
        assert_eq!(host.price("gpt-5", &usage), None);
    }

    /// A server refuses local-only agents. The app's service goes on to the sign-in check.
    /// The standalone host test covers Antigravity. Grok requires the desktop's workbench features.
    #[test]
    fn a_server_refuses_local_only_agents_and_the_apps_service_runs_them() {
        let local_only: Vec<SessionAgent> = SessionAgent::ALL
            .into_iter()
            .filter(|agent| nexus_workbench::harness::harness(*agent).session_features().local_only)
            .collect();
        assert!(local_only.contains(&SessionAgent::Antigravity));
        // Grok exists only with the workbench's `grok` feature.
        if let Some(grok) = SessionAgent::parse("grok") {
            assert!(local_only.contains(&grok));
        }
        for agent in local_only.into_iter().chain([SessionAgent::Acp]) {
            for on_server in [true, false] {
                let host = HeadlessHost::new(
                    None,
                    std::env::temp_dir(),
                    Hub::new(),
                    Shell::sh(),
                    on_server,
                    LocalProvidersOptIn::Disabled,
                );
                let request = LaunchRequest {
                    thread_id: "t".into(),
                    agent,
                    cwd: std::env::temp_dir(),
                    model: None,
                    via: Via::Subscription,
                    required_payer: None,
                    provider: None,
                    account_dir: None,
                    args: Vec::new(),
                    scope: "|".into(),
                    prompt_counts: None,
                    memory_sharing: Default::default(),
                };
                let runtime = tokio::runtime::Builder::new_current_thread().build();
                let error = runtime
                    .map(|rt| rt.block_on(host.launch(request)).err())
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                if agent == SessionAgent::Acp {
                    assert_eq!(error, nexus_workbench::local_acp::LOCAL_ONLY);
                    continue;
                }
                assert_eq!(
                    error.contains("must start on this computer"),
                    on_server,
                    "{agent:?} on_server={on_server}: {error}"
                );
                if !on_server {
                    assert!(error.contains("not signed in to Nexus"), "{agent:?}: {error}");
                }
            }
        }
    }

    #[tokio::test]
    async fn uncredentialed_standalone_host_has_the_local_key_and_requires_sign_in() {
        let host = HeadlessHost::new(
            None,
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Enabled(nexus_workbench::provider::LocalProviders {
                keys: Arc::new(nexus_desktop_core::provider_keys::OsProviderKeys),
            }),
        );
        // The wire key collides with the desktop's Local ledger. The server role still requires credentials.
        assert_eq!(host.session_scope(), SessionScope::Local);
        assert_eq!(host.scope(), "|");
        assert!(!host.shows_account_free_sessions());
        let subscription = LaunchRequest {
            thread_id: "t".into(),
            agent: SessionAgent::Claude,
            cwd: std::env::temp_dir(),
            model: None,
            via: Via::Subscription,
            required_payer: None,
            provider: None,
            account_dir: None,
            args: Vec::new(),
            scope: SessionScope::Local,
            prompt_counts: None,
            memory_sharing: Default::default(),
        };
        let saved = LaunchRequest {
            provider: Some(nexus_workbench::provider::InstanceId::new("key:test".into())),
            ..subscription.clone()
        };

        // A later owner check can also refuse the saved provider. Verify that neither request reaches a local route.
        let sign_in = host.current();
        let admitted = |request| {
            sign_in
                .local_launch(request, host.on_server, &host.local_providers_opt_in)
                .is_some()
        };
        assert_eq!(
            [admitted(&subscription), admitted(&saved)],
            [false, false],
            "local admission for [subscription, saved provider]"
        );

        let error = host.launch(subscription).await.expect_err("subscription refusal");
        assert!(
            error.contains("not signed in to Nexus") && error.contains(" login` on it"),
            "{error}"
        );
        assert_eq!(
            host.launch(saved).await.err().as_deref(),
            Some(nexus_workbench::provider::saved_provider_refusal(false).as_str())
        );
    }

    /// A cloud child starts on Gateway with this host's sign-in, and a host that is not signed in has no cloud.
    #[tokio::test]
    async fn the_signed_in_host_starts_cloud_sessions_on_its_gateway() {
        use nexus_workbench::linked::cloud::{CloudStart, StartedBy};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        // Gateway's ids are `cs_` and 40 hex digits; the client refuses any other.
        const SESSION: &str = "cs_1111111111111111111111111111111111111111";
        nexus_client::install_tls();
        let signed_out = HeadlessHost::new(
            None,
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            false,
            LocalProvidersOptIn::Disabled,
        );
        assert!(signed_out.cloud_sessions().is_none());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            while !String::from_utf8_lossy(&request).contains("\"idempotencyKey\"") {
                let n = stream.read(&mut chunk).await.expect("read");
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..n]);
            }
            let body = json!({ "id": SESSION, "state": "starting" }).to_string();
            let answer = format!(
                "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(answer.as_bytes()).await.expect("write");
            String::from_utf8_lossy(&request).to_string()
        });
        let credentials = crate::files::Credentials {
            gateway: format!("http://{addr}"),
            token: "nx_test".into(),
            org: Some("acme".into()),
            label: "test".into(),
        };
        let host = HeadlessHost::new(
            Some(&credentials),
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            false,
            LocalProvidersOptIn::Disabled,
        );
        let sessions = host
            .cloud_sessions()
            .expect("a signed-in host has Gateway's session routes");
        let session = sessions
            .start(CloudStart {
                repo: Some("acme/web".into()),
                agent: "claude".into(),
                model: None,
                prompt: "Fix it".into(),
                title: "Fix".into(),
                idempotency_key: "k1".into(),
                started_by: StartedBy::session("sess_1"),
                permission_mode: nexus_workbench::event::PermissionMode::Default,
            })
            .await
            .expect("started");
        assert_eq!(session.id, SESSION);
        let request = server.await.expect("server").to_lowercase();
        assert!(request.starts_with("post /v1/sessions "), "{request}");
        assert!(request.contains("authorization: bearer nx_test"), "{request}");
    }

    /// A cloud wake writes a fresh token to the credentials file: the host signs in again with it, so agent launches
    /// use it, and its history is redacted with it. Without a rewrite the sign-in stays as it was.
    #[test]
    fn a_rewritten_credentials_file_signs_the_host_in_again() {
        const OLD: &str = "nx_old_machine_token";
        const FRESH: &str = "nx_fresh_machine_token";
        let dir = tempfile::tempdir().expect("host folder");
        let path = dir.path().join(nexus_credentials::machine_key::CREDENTIALS_FILE);
        let saved = |token: &str, org: Option<&str>| crate::files::Credentials {
            gateway: "https://gateway.invalid".into(),
            token: token.into(),
            org: org.map(String::from),
            label: "box".into(),
        };
        saved(OLD, Some("acme")).save(&path).expect("credentials");
        let host = HeadlessHost::new(
            Some(&saved(OLD, Some("acme"))),
            dir.path().to_path_buf(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        host.follow_credentials(path.clone());
        assert!(!host.reload_credentials(), "nothing changed");
        assert_eq!(host.current().token.as_deref(), Some(OLD));

        // A wake writes the token, and no organization: the scope must not change with it.
        saved(FRESH, None).save(&path).expect("credentials");
        assert!(host.reload_credentials());
        assert_eq!(host.current().token.as_deref(), Some(FRESH));
        assert_eq!(host.current().gateway, "https://gateway.invalid");
        assert_eq!(host.scope(), "https://gateway.invalid|acme");
        assert!(
            host.history_secrets().expect("secrets").hides(FRESH),
            "the fresh token is redacted like the first one"
        );
        assert!(!host.reload_credentials(), "the same token again");
    }

    /// A host that starts with no token takes the file's token, Gateway and organization. It is a server feature only:
    /// the app's own service has no sign-in of its own to follow.
    #[test]
    fn a_host_with_no_token_adopts_the_credentials_file_on_a_server_only() {
        const FRESH: &str = "nx_fresh_machine_token";
        let dir = tempfile::tempdir().expect("host folder");
        let path = dir.path().join(nexus_credentials::machine_key::CREDENTIALS_FILE);
        let saved = crate::files::Credentials {
            gateway: "https://gateway.invalid".into(),
            token: FRESH.into(),
            org: Some("acme".into()),
            label: "box".into(),
        };
        saved.save(&path).expect("credentials");
        for (on_server, expected) in [(true, true), (false, false)] {
            let host = HeadlessHost::new(
                None,
                dir.path().to_path_buf(),
                Hub::new(),
                Shell::sh(),
                on_server,
                LocalProvidersOptIn::Disabled,
            );
            host.follow_credentials(path.clone());
            assert_eq!(host.reload_credentials(), expected, "on_server={on_server}");
            if expected {
                assert_eq!(host.current().token.as_deref(), Some(FRESH));
                assert_eq!(host.scope(), "https://gateway.invalid|acme");
                assert!(host.history_secrets().expect("secrets").hides(FRESH));
            } else {
                assert_eq!(host.current().token, None);
            }
        }
    }

    /// A launch reads the credentials file first: a wake's fresh token is the one its Gateway calls carry, not the
    /// one the heartbeat read up to a minute ago.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_launch_uses_the_token_the_credentials_file_holds() {
        use std::sync::Mutex as StdMutex;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        const OLD: &str = "nx_old_machine_token";
        const FRESH: &str = "nx_fresh_machine_token";
        nexus_client::install_tls();
        let dir = tempfile::tempdir().expect("host folder");
        let path = dir.path().join(nexus_credentials::machine_key::CREDENTIALS_FILE);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let saved = |token: &str| crate::files::Credentials {
            gateway: url.clone(),
            token: token.into(),
            org: Some("acme".into()),
            label: "box".into(),
        };
        saved(OLD).save(&path).expect("credentials");
        let auths = Arc::new(StdMutex::new(Vec::new()));
        let recorded = auths.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                let mut length = 0usize;
                while let Ok(n) = stream.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                            if let Some((name, value)) = line.split_once(':')
                                && name.eq_ignore_ascii_case("content-length")
                            {
                                length = value.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + length
                    {
                        break;
                    }
                }
                let Some(end) = header_end else { return };
                let head = String::from_utf8_lossy(&buf[..end]).to_string();
                recorded
                    .lock()
                    .expect("auths")
                    .push(crate::test_http::authorization(&head));
                let body = json!({ "id": "ses_1" }).to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        let program = dir.path().join("claude");
        nexus_workbench::process::write_fake_script(&program, "#!/bin/sh\nexit 0\n");
        let host = HeadlessHost::new(
            Some(&saved(OLD)),
            dir.path().to_path_buf(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        host.follow_credentials(path.clone());
        host.program_override.set(program).expect("program fixture");
        saved(FRESH).save(&path).expect("credentials");
        let request = LaunchRequest {
            thread_id: "t".into(),
            agent: SessionAgent::Claude,
            cwd: dir.path().to_path_buf(),
            model: Some("claude-opus-5-5".into()),
            via: Via::Nexus,
            required_payer: None,
            provider: None,
            account_dir: None,
            args: vec!["--model".into(), "claude-opus-5-5".into()],
            scope: format!("{url}|acme").into(),
            prompt_counts: None,
            memory_sharing: nexus_agent_memory::Sharing::Off,
        };
        // The fake Gateway answers what a launch needs, or refuses: the requests it saw are the point.
        let _ = host.launch(request).await;
        server.abort();
        let auths = auths.lock().expect("auths").clone();
        assert!(!auths.is_empty(), "the launch asked Gateway");
        assert!(auths.iter().all(|auth| auth == &format!("Bearer {FRESH}")), "{auths:?}");
    }

    #[test]
    fn server_app_tools_keep_redaction_when_cloud_config_arrives_late() {
        let directory = tempfile::tempdir().expect("host data");
        let paths = crate::files::Paths::at(directory.path().to_path_buf());
        let hub = Hub::new();
        let relay = crate::app_relay::AppRelay::bind(hub.clone(), Arc::new(|| ("test".into(), "test".into())))
            .expect("app relay");
        let host = HeadlessHost::new(
            None,
            paths.dir.clone(),
            hub,
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        assert!(!paths.cloud().exists());
        host.set_app_tools(crate::app_relay::AppTools::new("nexus-host".into(), relay));
        std::fs::write(paths.cloud(), br#"{"machineId":"cm_test"}"#).expect("late cloud config");

        let launch = host.app_tools().expect("app tools").launch(
            SessionAgent::Codex,
            "thread",
            "scope",
            "run",
            "https://example.invalid",
            "fake-mcp-token",
            None,
            Default::default(),
            &[],
        );
        assert!(launch.env.iter().any(|(name, value)| {
            name == crate::mcp::REDACTION_DIR_ENV && std::path::Path::new(value) == paths.dir
        }));
        assert!(launch.args.join(" ").contains(crate::mcp::REDACTION_DIR_ENV));
    }

    #[tokio::test]
    async fn child_session_requests_redact_their_content() {
        use nexus_workbench::linked::cloud::{CloudStart, StartedBy};
        use nexus_workbench::linked::local_child::{Delivered, Turn};

        const SESSION: &str = "cs_1111111111111111111111111111111111111111";
        const OLD: &str = "fake-previous-child-token";
        const NEW: &str = "fake-current-child-token";
        let dir = tempfile::tempdir().expect("host data");
        let (gateway, seen) = crate::test_http::gateway(4, |_, _| json!({ "id": SESSION, "state": "starting" })).await;
        let credentials = crate::files::Credentials {
            gateway,
            token: "fake-machine-token".into(),
            org: None,
            label: "test".into(),
        };
        let host = HeadlessHost::new(
            Some(&credentials),
            dir.path().into(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        let sessions = host.cloud_sessions().expect("cloud routes");
        let children = host.local_children().expect("local routes");
        let secrets = host.history_secrets().expect("host secret set");
        secrets.remember([OLD]);
        let start = CloudStart {
            repo: None,
            agent: "claude".into(),
            model: None,
            prompt: format!("Start with {OLD}"),
            title: format!("Title with {OLD}"),
            idempotency_key: "k1".into(),
            started_by: StartedBy::session("sess_1"),
            permission_mode: nexus_workbench::event::PermissionMode::Default,
        };
        sessions.start(start.clone()).await.expect("child started");
        assert_eq!(start.prompt, format!("Start with {OLD}"));
        crate::files::save_private(
            &dir.path().join(nexus_credentials::AGENT_ENV_FILE),
            &format!("GH_TOKEN={NEW}\n"),
        )
        .expect("rotated credential file");
        sessions
            .message(SESSION.into(), format!("{OLD} and {NEW}"))
            .await
            .expect("message");
        children
            .delivered(
                SESSION.into(),
                Delivered {
                    fencing_token: 1,
                    seq: 2,
                    thread_id: None,
                    error: Some(format!("Error: {NEW}")),
                },
            )
            .await
            .expect("delivery report");
        children
            .turn(
                SESSION.into(),
                Turn {
                    fencing_token: 1,
                    seq: 3,
                    status: "completed".into(),
                    text: format!("Result: {NEW}"),
                },
            )
            .await
            .expect("turn result");

        let requests = seen.await.expect("requests");
        for ((route, bytes), (suffix, fields)) in requests.into_iter().zip([
            (
                String::new(),
                vec![("prompt", "Start with [redacted]"), ("title", "Title with [redacted]")],
            ),
            (
                format!("/{SESSION}/messages"),
                vec![("text", "[redacted] and [redacted]")],
            ),
            (format!("/{SESSION}/delivered"), vec![("error", "Error: [redacted]")]),
            (format!("/{SESSION}/turns"), vec![("text", "Result: [redacted]")]),
        ]) {
            assert_eq!(route, format!("POST /v1/sessions{suffix}"));
            let text = String::from_utf8(bytes).expect("JSON text");
            assert!(!text.contains(OLD) && !text.contains(NEW));
            let body: Value = serde_json::from_str(&text).expect("request JSON");
            for (field, expected) in fields {
                assert_eq!(body[field], expected);
            }
        }
    }

    /// A session of another organization never starts on this host's sign-in: refused before Gateway is asked.
    #[test]
    fn refuses_a_launch_for_another_organization() {
        let credentials = crate::files::Credentials {
            gateway: "https://gateway.invalid".into(),
            token: "nx_test".into(),
            org: Some("acme".into()),
            label: "test".into(),
        };
        let host = HeadlessHost::new(
            Some(&credentials),
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        assert_eq!(host.scope(), "https://gateway.invalid|acme");
        let request = LaunchRequest {
            thread_id: "t".into(),
            agent: SessionAgent::Claude,
            cwd: std::env::temp_dir(),
            model: None,
            via: Via::Nexus,
            required_payer: None,
            provider: None,
            account_dir: None,
            args: Vec::new(),
            scope: "https://gateway.invalid|other".into(),
            prompt_counts: None,
            memory_sharing: Default::default(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        let error = runtime.map(|rt| rt.block_on(host.launch(request)).err()).ok().flatten();
        assert!(
            error.as_deref().is_some_and(|e| e.contains("another organization")),
            "{error:?}"
        );
    }

    /// Switching to a cloud destination checks the same files a launch does: unsupported plans and a missing
    /// provisioned plan sign-in are refused before the old agent stops. A local or self-hosted machine is unchanged.
    #[test]
    fn cloud_switch_preflight_refuses_unsupported_plans_and_missing_plan_credentials() {
        let cloud = tempfile::tempdir().expect("cloud fixture");
        std::fs::write(cloud.path().join("cloud.json"), r#"{"machineId":"bx_1"}"#).expect("cloud file");
        let mut host = HeadlessHost::new(
            None,
            cloud.path().to_path_buf(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        // The machine's home, not this computer's: Codex's own sign-in is looked for there.
        let home = cloud.path().join("home");
        host.plan_sign_in_env = Some(HashMap::from([("HOME".into(), home.display().to_string())]));
        let cloud_machine = HeadlessMachine {
            home: cloud.path().to_path_buf(),
            host: Arc::new(host),
        };
        let choice = |agent, via| nexus_workbench::agent_switch::AgentSwitch {
            expected_agent: if agent == SessionAgent::Codex {
                SessionAgent::Claude
            } else {
                SessionAgent::Codex
            },
            agent,
            via,
            model: None,
            effort: None,
            account: None,
            fast: false,
        };
        // Codex's plan needs the machine's own sign-in first: a switch shows no code.
        let refused = cloud_machine
            .switch_refusal(&choice(SessionAgent::Codex, Via::Subscription))
            .expect("Codex is not signed in on this cloud machine");
        assert!(refused.contains("Codex") && refused.contains("Team API"), "{refused}");
        std::fs::create_dir_all(home.join(".codex")).expect("Codex's folder");
        std::fs::write(home.join(".codex/auth.json"), "{}").expect("the machine's own sign-in");
        assert_eq!(
            cloud_machine.switch_refusal(&choice(SessionAgent::Codex, Via::Subscription)),
            None
        );
        assert_eq!(
            cloud_machine.switch_refusal(&choice(SessionAgent::Codex, Via::Nexus)),
            None
        );

        let refused = cloud_machine
            .switch_refusal(&choice(SessionAgent::Claude, Via::Subscription))
            .expect("Claude has no plan sign-in on this cloud machine");
        assert!(
            refused.contains("Claude") && refused.contains("plan sign-in"),
            "{refused}"
        );
        assert_eq!(
            cloud_machine.switch_refusal(&choice(SessionAgent::Claude, Via::Nexus)),
            None
        );

        // A file with only another key still lacks the plan sign-in.
        nexus_client::config::write_private(&cloud.path().join("agent.env"), b"GH_TOKEN=ghp_fixture\n")
            .expect("github credential");
        assert!(
            cloud_machine
                .switch_refusal(&choice(SessionAgent::Claude, Via::Subscription))
                .is_some()
        );
        // The provisioned plan sign-in lets the choice through.
        nexus_client::config::write_private(&cloud.path().join("agent.env"), b"CLAUDE_CODE_OAUTH_TOKEN=fake-plan\n")
            .expect("plan credential");
        assert_eq!(
            cloud_machine.switch_refusal(&choice(SessionAgent::Claude, Via::Subscription)),
            None
        );

        // A local or self-hosted host keeps its own sign-ins: no cloud file, no cloud plan admission.
        let local = tempfile::tempdir().expect("local fixture");
        let local_machine = HeadlessMachine {
            home: local.path().to_path_buf(),
            host: Arc::new(HeadlessHost::new(
                None,
                local.path().to_path_buf(),
                Hub::new(),
                Shell::sh(),
                true,
                LocalProvidersOptIn::Disabled,
            )),
        };
        assert_eq!(
            local_machine.switch_refusal(&choice(SessionAgent::Claude, Via::Subscription)),
            None
        );
        assert_eq!(
            local_machine.switch_refusal(&choice(SessionAgent::Codex, Via::Subscription)),
            None
        );
    }

    /// Codex on a ChatGPT plan was refused on a cloud machine until 2026-12-16. Now it waits for the machine's own
    /// sign-in, and with none it is refused after the wait with the way out, before Gateway is asked. Team API never
    /// waits.
    #[test]
    fn a_cloud_machine_refuses_codex_on_a_chatgpt_plan_only_without_its_sign_in() {
        let dir = std::env::temp_dir().join(format!("nh-cloud-plan-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("cloud.json"), r#"{"machineId":"bx_1"}"#);
        let credentials = crate::files::Credentials {
            gateway: "https://gateway.invalid".into(),
            token: "nx_test".into(),
            org: Some("acme".into()),
            label: "test".into(),
        };
        let mut host = HeadlessHost::new(
            Some(&credentials),
            dir.clone(),
            Hub::new(),
            Shell::sh(),
            true,
            LocalProvidersOptIn::Disabled,
        );
        host.device_sign_in_wait = Duration::from_millis(300);
        host.plan_sign_in_env = Some(HashMap::from([("HOME".into(), dir.join("home").display().to_string())]));
        let request = |via| LaunchRequest {
            thread_id: "t".into(),
            agent: SessionAgent::Codex,
            cwd: std::env::temp_dir(),
            model: None,
            via,
            required_payer: None,
            provider: None,
            account_dir: None,
            args: Vec::new(),
            scope: "https://gateway.invalid|acme".into(),
            prompt_counts: None,
            memory_sharing: Default::default(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        let launch = |via| {
            runtime
                .as_ref()
                .ok()
                .and_then(|rt| rt.block_on(host.launch(request(via))).err())
        };
        let refused = launch(Via::Subscription);
        assert!(
            refused
                .as_deref()
                .is_some_and(|e| e.contains("not signed in on this cloud machine") && e.contains("Team API")),
            "{refused:?}"
        );
        // Through Nexus it goes on (and fails later here, at the unreachable Gateway or a missing Codex, not on the plan).
        let other = launch(Via::Nexus);
        assert!(other.as_deref().is_none_or(|e| !e.contains("Team API")), "{other:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Agy in the app's service follows Settings' Sandbox switch, as the app's binary reads it.
    #[test]
    fn agy_in_the_apps_service_follows_the_sandbox_switch() {
        let host = HeadlessHost::new(
            None,
            std::env::temp_dir(),
            Hub::new(),
            Shell::sh(),
            false,
            LocalProvidersOptIn::Disabled,
        );
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let read = on.clone();
        crate::local::set_antigravity_sandbox(Arc::new(move || read.load(std::sync::atomic::Ordering::SeqCst)));
        assert!(host.antigravity_sandbox());
        on.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(!host.antigravity_sandbox(), "read each time agy starts");
    }

    #[cfg(unix)]
    #[test]
    fn auto_launch_routes_through_agents_route_and_cloud_keeps_builtin_tools() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        nexus_client::install_tls();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let dir = std::env::temp_dir().join(format!("nh-auto-route-{}-{}", std::process::id(), now_ms()));
            std::fs::create_dir_all(&dir).expect("dir");
            let claude = dir.join("claude");
            nexus_workbench::process::write_fake_script(&claude, "#!/bin/sh\nexit 0\n");

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let routed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let routed_flag = routed.clone();
            let server = tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let routed_flag = routed_flag.clone();
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 4096];
                        let mut header_end = None;
                        let mut content_len = 0usize;
                        while let Ok(n) = stream.read(&mut chunk).await {
                            if n == 0 {
                                break;
                            }
                            buf.extend_from_slice(&chunk[..n]);
                            if header_end.is_none()
                                && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                            {
                                header_end = Some(pos + 4);
                                let head = String::from_utf8_lossy(&buf[..pos]);
                                for line in head.lines() {
                                    if let Some((k, v)) = line.split_once(':')
                                        && k.eq_ignore_ascii_case("content-length")
                                    {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                            if let Some(end) = header_end
                                && buf.len() >= end + content_len
                            {
                                break;
                            }
                        }
                        let Some(end) = header_end else { return };
                        let head = String::from_utf8_lossy(&buf[..end]);
                        let path = head
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, payload) = match path {
                            "/v1/tenants/me" => (200, json!({ "agentSubscriptions": true })),
                            "/v1/orgs/settings" => (200, json!({ "webSearch.engine": "borrowed" })),
                            "/v1/agents/route" => {
                                routed_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                                (
                                    200,
                                    json!({
                                        "result": "ask_for_paid_fallback",
                                        "model": "anthropic/claude-opus-5.5",
                                        "providerModel": "claude-opus-5-5",
                                        "access": "nexus"
                                    }),
                                )
                            }
                            "/v1/agents/sessions" => (200, json!({ "id": "ses_1" })),
                            "/v1/models?status=all" => (200, json!({ "data": [] })),
                            _ => (404, json!({})),
                        };
                        let body = payload.to_string();
                        let resp = format!(
                            "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });

            let gateway = format!("http://{addr}");
            let credentials = crate::files::Credentials {
                gateway: gateway.clone(),
                token: "nx_test".into(),
                org: Some("acme".into()),
                label: "test".into(),
            };
            let host = HeadlessHost::new(
                Some(&credentials),
                dir.clone(),
                Hub::new(),
                Shell::sh(),
                false,
                LocalProvidersOptIn::Disabled,
            );
            let _ = host.program_override.set(claude.clone());
            let request = LaunchRequest {
                thread_id: "t".into(),
                agent: SessionAgent::Claude,
                cwd: dir.clone(),
                model: Some("auto".into()),
                via: Via::Nexus,
                required_payer: None,
                provider: None,
                account_dir: None,
                args: vec!["--model".into(), "auto".into()],
                scope: format!("{gateway}|acme").into(),
                prompt_counts: Some(nexus_client::auto_route::Counts::of("hello", false)),
                memory_sharing: nexus_agent_memory::Sharing::Off,
            };
            let launched = host.launch(request).await.expect("headless auto launch");
            assert_eq!(
                launched.spawn.env.get(nexus_agent_memory::tools::SHARING_ENV).map(String::as_str),
                Some("off")
            );
            assert!(routed.load(std::sync::atomic::Ordering::SeqCst));
            assert_eq!(launched.model.as_deref(), Some("claude-opus-5-5"));
            assert!(
                launched
                    .spawn
                    .args
                    .windows(2)
                    .any(|w| w == ["--model", "claude-opus-5-5"]),
                "{:?}",
                launched.spawn.args
            );
            let codex = dir.join("codex");
            process::write_fake_script(
                &codex,
                r#"#!/bin/sh
if [ "$1 $2" = "debug models" ]; then
    printf '%s' '{"models":[]}'
else
    printf '%s\n' "$@"
fi
"#,
            );
            let host = Arc::new(HeadlessHost::new(
                Some(&credentials),
                dir.clone(),
                Hub::new(),
                Shell::sh(),
                true,
                LocalProvidersOptIn::Disabled,
            ));
            host.set_cloud_tools(crate::cloud_tools::CloudHost {
                program: dir.join("fake-nexus-host"),
                memory_copy: dir.join("memory"),
            });
            host.program_override.set(codex).expect("Codex fixture");
            let request = LaunchRequest {
                thread_id: "cloud".into(),
                agent: SessionAgent::Codex,
                cwd: dir.clone(),
                model: Some("gpt-example".into()),
                via: Via::Nexus,
                required_payer: None,
                provider: None,
                account_dir: None,
                args: Vec::new(),
                scope: format!("{gateway}|acme").into(),
                prompt_counts: None,
                memory_sharing: nexus_agent_memory::Sharing::Off,
            };
            let launch = host.launch(request).await.expect("cloud Codex launch");
            assert_eq!(
                launch.attribution.expect("cloud attribution").configured_mcp,
                Some(vec!["nexus".to_owned()])
            );
            assert!(!launch.spawn.env.contains_key(nexus_workbench::mcp_servers::APP_TOKEN_VAR));
            assert!(!launch.spawn.env.contains_key(nexus_workbench::mcp_servers::APP_ADDRESS_VAR));
            let output = process::async_command(&launch.spawn.program)
                .args(launch.spawn.args)
                .env_clear()
                .envs(launch.spawn.env)
                .current_dir(launch.spawn.cwd)
                .output()
                .await
                .expect("fake Codex output");
            assert!(output.status.success());
            let args = String::from_utf8(output.stdout).expect("fake Codex arguments");
            assert!(args.contains("mcp_servers.nexus="), "{args}");
            assert!(!args.contains("nexus_browser"), "{args}");
            assert!(!args.contains(r#"web_search="disabled""#), "{args}");

            server.abort();
            let _ = std::fs::remove_dir_all(&dir);
        });
    }
}
