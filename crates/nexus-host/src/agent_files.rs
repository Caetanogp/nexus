//! What a person puts in the host's folder for the agents it starts: `agent.env` (credentials) and `mcp.json` (tools).
//!
//! Desktop writes the person's Claude token to `<root>/agent.env` and the browser tool to `<root>/mcp.json`.
//! The files let the next session pick up changes without a host restart or a token in command arguments.
//! A person who sets up the machine by hand can use the same files.
//!
//! Both are read fresh at every agent start ([`AgentFiles::apply`]), never cached.
//!
//! # `agent.env`
//!
//! `KEY=VALUE` lines. Blank lines and lines starting with `#` are skipped, `export ` before a key is allowed, and a
//! value may be wrapped in one pair of single or double quotes. Nothing else is interpreted (no `$VAR`, no escapes).
//! Only these keys are ever read; any other line is ignored, and neither its key nor its value is logged:
//!
//! - `CLAUDE_CODE_OAUTH_TOKEN`: the long-lived sign-in `claude setup-token` prints. Passed to Claude Code only for a
//!   session on the person's Claude plan ([`Via::Subscription`]) and only on the agent's own login: not on the
//!   Gateway route (where Claude Code signs in with `ANTHROPIC_AUTH_TOKEN`, and a second credential would compete
//!   with it and bill the wrong place), not to Codex, and not for an extra Claude account (its own `CLAUDE_CONFIG_DIR`
//!   login would lose to the token, and the session would run on the wrong account). A session on one of a cloud
//!   machine's extra plan accounts gets that account's token instead, from the account's own `agent.env`
//!   ([`AgentFiles::plan_account_token`]), under the same private-file rule.
//! - `GH_TOKEN` and `GITHUB_TOKEN`: a person can set these by hand for any agent on any route.
//!   Desktop provisions its GitHub token through the GitHub CLI login.
//!
//! Repository resume hooks wait until `agent.env` contains an allowed pair. The hooks receive the host environment
//! and the file's GitHub keys. Agent plan sign-ins stay out of the hook environment.
//!
//! [`plan_credential`] reads the variable from `nexus_credentials` for the kind returned by `CloudAgent::plan_sign_in`.
//! A Claude plan launch with no sign-in yet waits a bounded time for `agent.env`, then is refused
//! ([`AgentFiles::lacks_plan_sign_in`]). It never starts signed out.
//!
//! Codex on the person's ChatGPT plan gets nothing from `agent.env`. The computer's `auth.json` is never copied: its
//! refresh token rotates, so the copy and the computer would sign each other out. Instead the app runs
//! `codex login --device-auth` on the machine and shows the code (`nexus_cloud::desktop::Cloud::codex_sign_in`). The
//! launch waits for that sign-in, `$CODEX_HOME/auth.json` (else `~/.codex/auth.json`), for at most
//! `DEVICE_SIGN_IN_WAIT`, then is refused ([`AgentFiles::lacks_device_sign_in`]). The machine keeps the file while it
//! sleeps, so a wake asks for no new code.
//!
//! The file must be readable by its owner only. A file anyone else can read (any group or other permission bit) is
//! refused whole: a warning is printed once, and nothing in it is used, because a secret that was already exposed is
//! better replaced than quietly honoured. A missing file means nothing to pass. Values are never logged.
//!
//! # `mcp.json`
//!
//! Claude Code's own `--mcp-config` format, `{ "mcpServers": { "<name>": { ... } } }`: the servers are added to the
//! ones the agent already has (the person's own, from `~/.claude.json`, included). It is under the same private-file
//! rule, because a server's `env` or `headers` often hold keys. A file that is not that shape is refused with one
//! warning. Claude Code gets them as `--mcp-config`. Codex gets each server with a command or a URL as a `-c
//! mcp_servers.<name>=…` override before `app-server`; a server with its own `env` or `headers` is left out for Codex,
//! because Codex's overrides would put those values on the command line.
//!
//! # The Nexus CLI's sign-in
//!
//! On a cloud machine every agent gets a signed-in `nexus` ([`AgentFiles::nexus_cli`]): the machine's own key, in a
//! config file under `run/` that `NEXUS_CONFIG` names. The image holds no sign-in, and `run/` is never saved. With
//! `NEXUS_HOST_CLI_REDACTION=1` on the host, that `nexus` has the host redact known secret values from its writes, as
//! the built-in `nexus` server does.
//!
//! # A native session's fence
//!
//! Inside a native session the agent starts with the session and its fencing token in its environment
//! ([`nexus_client::fence::SESSION_VAR`], [`nexus_client::fence::TOKEN_VAR`]), and the Nexus MCP server (`nexus mcp`)
//! sends both on each connector change. Each agent must pass them on to its MCP servers:
//!
//! - Claude Code and Nexus's own agent start a stdio server with their whole environment, so it gets the fence.
//! - Codex starts a stdio server with a few variables only (`HOME`, `PATH`, …) and the ones its `env_vars` names. So
//!   each stdio server of `mcp.json` names the two variables in its `env_vars`. Each stdio server of the person's own
//!   `config.toml` (`$CODEX_HOME`, else `~/.codex`) gets a `-c mcp_servers.<name>.env_vars=[…]` override with its own
//!   names first and the two after: the file is never written, and the person's other settings stay as they are. A
//!   server with a URL gets nothing (its `env_vars` is an error in Codex), and a server in a project's own
//!   `.codex/config.toml` is not read.
//! - Antigravity runs on the person's Google plan only, which a cloud machine refuses ([`AgentFiles::launch_refusal`]),
//!   so it never runs a native session.
//! - OpenCode takes its servers through ACP. The app relay puts the fence in the built-in server's launcher
//!   environment. This host gives OpenCode no servers through `mcp.json`.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use nexus_credentials::machine_key::{CLI_CONFIG_ENV as NEXUS_CONFIG, CLI_CONFIG_PATH, CLI_REDACTION_FIELD};
use nexus_credentials::{AGENT_ENV_FILE, person_github};
use nexus_workbench::cloud_agent::{DEVICE_SIGN_IN_WAIT, plan_sign_in_env, signs_in_on_machine, token_vars};
use nexus_workbench::event::{SessionAgent, Via};
use serde_json::{Map, Value, json};

use crate::secrets::HistorySecrets;

/// GitHub's tokens in `agent.env`, for any agent on any route.
pub const GITHUB_KEYS: [&str; 2] = person_github::ENV_NAMES;

/// Whether a session may be handed `key` from `agent.env`: an agent's plan sign-in ([`plan_credentials`]) or one of
/// [`GITHUB_KEYS`]. No other key is ever read.
pub fn is_agent_env_key(key: &str) -> bool {
    GITHUB_KEYS.contains(&key) || plan_credentials().contains(&key)
}

/// Every agent's plan sign-in variable in `agent.env`.
pub fn plan_credentials() -> Vec<&'static str> {
    token_vars()
}

/// The variable that holds `agent`'s plan sign-in in `agent.env`, if it has one.
pub fn plan_credential(agent: SessionAgent) -> Option<&'static str> {
    plan_sign_in_env(agent)
}

/// Gateway's file on a cloud machine (crate::cloud): with it, this folder is a cloud machine's.
const CLOUD_FILE: &str = "cloud.json";

/// More than any real file; a bigger one is something else, and is not read.
const MAX_BYTES: u64 = 256 * 1024;

/// The host's folder, and which of its files were last found unusable (so each is warned about once, and again if it
/// is fixed and then breaks again).
pub struct AgentFiles {
    root: PathBuf,
    warned: Mutex<HashSet<&'static str>>,
    history_secrets: Option<HistorySecrets>,
    cli_redaction: bool,
}

/// Turns on [`AgentFiles::with_cli_redaction`] on a cloud machine's host when set to `1`. Off by default.
pub const CLI_REDACTION_ENV: &str = "NEXUS_HOST_CLI_REDACTION";

impl AgentFiles {
    pub fn new(root: PathBuf) -> AgentFiles {
        AgentFiles {
            root,
            warned: Mutex::new(HashSet::new()),
            history_secrets: None,
            cli_redaction: false,
        }
    }

    /// Has the agent's signed-in `nexus` ([`AgentFiles::nexus_cli`]) ask this host to redact the known secret values
    /// in each write's body, as the built-in `nexus` server does. Needs [`AgentFiles::with_history_secrets`]: without
    /// the host's known values there is nothing to redact with.
    pub(crate) fn with_cli_redaction(mut self, on: bool) -> Self {
        self.cli_redaction = on;
        self
    }

    pub(crate) fn with_history_secrets(mut self, secrets: Option<HistorySecrets>) -> Self {
        self.history_secrets = secrets;
        self
    }

    /// Adds what the files give an agent about to start: the allowed variables into `env`, and for Claude the tools of
    /// `mcp.json` before `args`. Called on every launch, after the host built its own environment and before
    /// nexus-client's `agent_launch` (which strips what must not reach the route the session runs on).
    ///
    /// `own_login` is false for a session on an extra account: it signs in with that account's folder, so the Claude
    /// token stays out.
    pub fn apply(
        &self,
        agent: SessionAgent,
        via: Via,
        own_login: bool,
        args: &mut Vec<String>,
        env: &mut std::collections::HashMap<String, String>,
    ) {
        let plan = (via == Via::Subscription && own_login)
            .then(|| plan_credential(agent))
            .flatten();
        let credentials = plan_credentials();
        for (key, value) in self.agent_env() {
            let a_plan = credentials.contains(&key.as_str());
            if a_plan && plan != Some(key.as_str()) {
                continue;
            }
            env.insert(key, value);
        }
        // A cloud machine copies this folder to Nexus, so the person keeps its files after the machine sleeps.
        if crate::cloud::CloudFile::load(&self.root.join(CLOUD_FILE)).is_some()
            && let Some(folder) = crate::outputs::folder()
        {
            env.insert(crate::outputs::ENV.to_string(), folder.to_string_lossy().into_owned());
        }
        let servers = self.mcp_servers();
        match agent.coding() {
            Some(nexus_client::agent_entries::Agent::Claude) => {
                if let Some(servers) = servers {
                    args.insert(0, format!("--mcp-config={}", json!({ "mcpServers": servers })));
                }
            }
            Some(nexus_client::agent_entries::Agent::Codex) => {
                let servers = servers.unwrap_or_default();
                let mut overrides = codex_overrides(&servers);
                // Inside a native session, the person's own servers get the fence too (the module's notes).
                let mut vars = Vec::new();
                if FENCE_VARS.iter().all(|name| env.contains_key(*name)) {
                    vars.extend(FENCE_VARS.map(str::to_owned));
                }
                if env.contains_key(nexus_agent_memory::tools::SHARING_ENV) {
                    vars.push(nexus_agent_memory::tools::SHARING_ENV.into());
                }
                if !vars.is_empty() {
                    let own = nexus_workbench::mcp_servers::codex_memory::profile_env_overrides(env, &vars);
                    // A server of `mcp.json` replaces the person's of the same name, and already has the fence.
                    overrides.extend(
                        own.into_iter()
                            .filter(|(name, _)| !servers.contains_key(name))
                            .map(|(_, o)| o),
                    );
                }
                // Before `app-server`, where Codex reads its options.
                let at = args.iter().position(|arg| arg == "app-server").unwrap_or(0);
                let overrides = overrides.into_iter().flat_map(|pair| ["-c".to_string(), pair]);
                args.splice(at..at, overrides);
            }
            // OpenCode receives the fenced built-in server through ACP.
            Some(
                nexus_client::agent_entries::Agent::Antigravity
                | nexus_client::agent_entries::Agent::Opencode
                | nexus_client::agent_entries::Agent::Grok,
            )
            | None => {}
        }
    }

    /// The local desktop service takes only the user's MCP file. Its agent.env has a separate payer.
    pub(crate) fn apply_local_mcp(
        &self,
        agent: SessionAgent,
        args: &mut Vec<String>,
        native: &mut nexus_workbench::local_provider::NativeMcp,
    ) -> Result<(), String> {
        let variable = match agent {
            SessionAgent::Claude => "ANTHROPIC_API_KEY",
            SessionAgent::Codex => nexus_client::agents::CODEX_KEY_ENV,
            _ => return Ok(()),
        };
        let Some(servers) = self.read_mcp_servers() else {
            if !matches!(self.root.join("mcp.json").try_exists(), Ok(false)) {
                native.unresolved();
            }
            return Ok(());
        };
        if servers.is_empty() {
            return Ok(());
        }
        for (name, entry) in &servers {
            if entry.get("command").is_none() || entry.get("enabled").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            native.include(name);
            let env = entry
                .get("env")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|values| values.keys().map(String::as_str));
            let forwarded = entry
                .get("env_vars")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str);
            if env.chain(forwarded).any(|name| {
                if cfg!(windows) {
                    name.eq_ignore_ascii_case(variable)
                } else {
                    name == variable
                }
            }) {
                return Err(format!(
                    "A host MCP server declares {variable}. Rename that secret before starting this session."
                ));
            }
        }
        if agent == SessionAgent::Claude {
            args.insert(0, format!("--mcp-config={}", json!({ "mcpServers": servers })));
        } else {
            let at = args.iter().position(|arg| arg == "app-server").unwrap_or(0);
            args.splice(
                at..at,
                codex_overrides(&servers)
                    .into_iter()
                    .flat_map(|entry| ["-c".into(), entry]),
            );
        }
        Ok(())
    }

    /// Self-hosted sessions use the host's platform. Cloud machines require a sign-in for personal plans: one from
    /// `agent.env`, or one the agent made on the machine (Codex's device code).
    pub fn launch_refusal(&self, agent: SessionAgent, via: Via) -> Option<String> {
        self.refusal(agent, via, false, None)
    }

    /// Whether a plan launch on a cloud machine still waits for the agent's own sign-in there ([`signs_in_on_machine`]):
    /// Codex's `auth.json` in the profile folder `env` names. False off a cloud machine and on Team API.
    pub fn lacks_device_sign_in(&self, agent: SessionAgent, via: Via, env: &HashMap<String, String>) -> bool {
        signs_in_on_machine(agent, via)
            && crate::cloud::CloudFile::load(&self.root.join(CLOUD_FILE)).is_some()
            && !device_signed_in(agent, env)
    }

    /// What a plan launch says when nobody finished the sign-in on the machine within `DEVICE_SIGN_IN_WAIT`.
    pub fn no_device_sign_in(agent: SessionAgent) -> String {
        let label = nexus_workbench::driver::label(agent);
        format!(
            "{label} was not signed in on this cloud machine within {} minutes. Start the session again to get a new \
             code, or select Team API.",
            DEVICE_SIGN_IN_WAIT.as_secs() / 60
        )
    }

    /// Whether a plan launch on a cloud machine still lacks the person's sign-in. Gateway starts a session as soon as
    /// the machine's setup is ready, and the app may write `agent.env` seconds later, so the host waits for it.
    ///
    /// False off a cloud machine, for a run paid by Nexus, for an extra account (`own_login` false), and for an agent
    /// with no plan sign-in variable. False too when the machine has its own sign-in: the variable in `env`, or Claude
    /// Code's `.credentials.json` in `CLAUDE_CONFIG_DIR` or `~/.claude`.
    pub fn lacks_plan_sign_in(
        &self,
        agent: SessionAgent,
        via: Via,
        own_login: bool,
        env: &HashMap<String, String>,
    ) -> bool {
        if via != Via::Subscription || !own_login {
            return false;
        }
        let Some(key) = plan_credential(agent) else {
            return false;
        };
        if crate::cloud::CloudFile::load(&self.root.join(CLOUD_FILE)).is_none()
            || env.get(key).is_some_and(|value| !value.is_empty())
        {
            return false;
        }
        let config = match env.get("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
            Some(dir) => Some(PathBuf::from(dir)),
            None => env.get("HOME").map(|home| PathBuf::from(home).join(".claude")),
        };
        if agent == SessionAgent::Claude && config.is_some_and(|dir| dir.join(".credentials.json").is_file()) {
            return false;
        }
        !self.agent_env().iter().any(|(name, _)| name == key)
    }

    /// What a plan launch says when the person's sign-in did not reach the cloud machine in time.
    pub fn no_plan_sign_in(agent: SessionAgent) -> String {
        format!(
            "{} has no plan sign-in on this cloud machine yet. Open Nexus Desktop with your Claude token saved in \
             Settings › Cloud, then send the message again. Or select Team API.",
            nexus_workbench::driver::label(agent)
        )
    }

    /// Check the default plan sign-in before stopping a process. Extra accounts use their own profiles,
    /// not the credential from `agent.env`, as in [`Self::apply`]. An agent that signs in on the machine must have
    /// done so already: a switch shows no code, so its launch would only wait. `env` is the agent's environment.
    pub fn switch_refusal(
        &self,
        target: &nexus_workbench::agent_switch::AgentSwitch,
        env: &HashMap<String, String>,
    ) -> Option<String> {
        self.refusal(target.agent, target.via, target.account.is_none(), Some(env))
    }

    fn refusal(
        &self,
        agent: SessionAgent,
        via: Via,
        check_default_login: bool,
        env: Option<&HashMap<String, String>>,
    ) -> Option<String> {
        if let Err(reason) = nexus_workbench::local_acp::require_builtin(agent) {
            return Some(reason);
        }
        if crate::cloud::CloudFile::load(&self.root.join(CLOUD_FILE)).is_none() {
            return agent.local_launch_refusal();
        }
        if via != Via::Subscription || agent == SessionAgent::Nexus {
            return None;
        }
        let label = nexus_workbench::driver::label(agent);
        if signs_in_on_machine(agent, via) {
            return env.filter(|env| !device_signed_in(agent, env)).map(|_| {
                format!(
                    "{label} is not signed in on this cloud machine. Start a new {label} session on your plan to \
                     sign in with a code, or select Team API."
                )
            });
        }
        let Some(key) = plan_credential(agent) else {
            return Some(format!(
                "{label} can't use a personal plan on a cloud machine. Start the session on Team API: it runs through Nexus."
            ));
        };
        (check_default_login && !self.agent_env().iter().any(|(name, _)| name == key))
            .then(|| format!("{label} has no plan sign-in on this cloud machine. Add the sign-in or select Team API."))
    }

    /// Signs the Nexus CLI in for an agent on a cloud machine: it writes the machine's own Gateway and key to
    /// `<root>/run/nexus-cli.json` (0600) and points `NEXUS_CONFIG` there. Then `nexus` in the agent's shell works,
    /// for any agent. `nexus __agent` reads `NEXUS_API_KEY` itself, but the CLI's other commands read only their
    /// config. The image holds no sign-in, and `run/` is never in a snapshot, so the key stays out of the image.
    ///
    /// With [`AgentFiles::with_cli_redaction`] the file also names this host's folder
    /// ([`nexus_credentials::machine_key::CLI_REDACTION_FIELD`]): the CLI then has the host redact the known secret
    /// values in each write's body before it sends it, and refuses the write when the host cannot.
    ///
    /// It does nothing on a person's own server, when `NEXUS_CONFIG` is set, or when the person signed the CLI in
    /// on the machine themselves (`~/.nexus/factory/config.json` has a key). The file is written at each start, so a
    /// replaced key applies to the next session. The CLI's own fields in it (its chat session) stay.
    pub fn nexus_cli(&self, gateway: &str, token: &str, env: &mut HashMap<String, String>) {
        use nexus_client::config;
        if crate::cloud::CloudFile::load(&self.root.join(CLOUD_FILE)).is_none()
            || env.get(NEXUS_CONFIG).is_some_and(|path| !path.is_empty())
        {
            return;
        }
        let home = |name: &str| (name == "HOME").then(|| env.get(name).cloned()).flatten();
        let own = config::default_config_path(&home);
        if config::load_config(&own, &|_| None).api_key.is_some() {
            return;
        }
        let path = self.root.join(CLI_CONFIG_PATH);
        let mut cli = config::load_config(&path, &|_| None);
        cli.url = gateway.trim_end_matches('/').to_string();
        cli.api_key = Some(token.to_string());
        cli.kind = Some("api".into());
        if self.cli_redaction && self.history_secrets.is_some() {
            cli.extra.insert(
                CLI_REDACTION_FIELD.into(),
                self.root.to_string_lossy().into_owned().into(),
            );
        } else {
            cli.extra.remove(CLI_REDACTION_FIELD);
        }
        match config::save_default_config(&path, &cli) {
            Ok(()) => {
                env.insert(NEXUS_CONFIG.into(), path.to_string_lossy().into_owned());
            }
            Err(error) => eprintln!(
                "nexus-host: the agent's `nexus` stays signed out: {} could not be written ({})",
                path.display(),
                error.kind()
            ),
        }
    }

    /// The names of the servers `mcp.json` adds, for the session's record.
    pub fn mcp_names(&self) -> Vec<String> {
        self.mcp_servers()
            .map(|servers| servers.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// The allowed pairs of `agent.env`, empty when the file is missing, unreadable or not private.
    pub fn agent_env(&self) -> Vec<(String, String)> {
        let Some(text) = self.read(AGENT_ENV_FILE, true) else {
            return Vec::new();
        };
        let env = parse_env(&text);
        if let Some(secrets) = &self.history_secrets {
            secrets.remember(env.iter().map(|(_, value)| value.as_str()));
        }
        env
    }

    /// Learn current values without changing which warnings an agent launch has seen.
    pub(crate) fn learn_history_secrets(&self) {
        let Some(secrets) = &self.history_secrets else { return };
        if let Some(text) = self.read(AGENT_ENV_FILE, false) {
            secrets.remember(parse_env(&text).iter().map(|(_, value)| value.as_str()));
        }
        for file in crate::plan_accounts::files(&self.root) {
            if let Ok(Some(text)) = read_private(&file) {
                secrets.remember(parse_env(&text).iter().map(|(_, value)| value.as_str()));
            }
        }
        if let Some(text) = self.read("mcp.json", false)
            && let Ok(servers) = parse_mcp(&text)
        {
            secrets.remember_mcp_credentials(&servers);
        }
    }

    /// Builds the resume hook environment once `agent.env` contains an allowed pair.
    pub(crate) fn hook_env(&self, base: impl FnOnce() -> HashMap<String, String>) -> Option<Vec<(String, String)>> {
        let credentials = self.agent_env();
        if credentials.is_empty() {
            return None;
        }
        let mut env = base();
        let plan_keys = plan_credentials();
        env.retain(|key, _| !plan_keys.contains(&key.as_str()));
        env.extend(
            credentials
                .into_iter()
                .filter(|(key, _)| GITHUB_KEYS.contains(&key.as_str())),
        );
        Some(env.into_iter().collect())
    }

    /// The plan sign-in of the token account in `dir` (`nexus_workbench::accounts`): the variable and its value. None
    /// when its file is missing or not private, or the agent has no plan sign-in on a cloud machine.
    pub(crate) fn plan_account_token(&self, agent: SessionAgent, dir: &Path) -> Option<(&'static str, String)> {
        let key = plan_credential(agent)?;
        let text = read_private(&dir.join(AGENT_ENV_FILE)).ok().flatten()?;
        let (_, token) = parse_env(&text).into_iter().find(|(name, _)| name == key)?;
        if let Some(secrets) = &self.history_secrets {
            secrets.remember([token.as_str()]);
        }
        Some((key, token))
    }

    /// The `mcpServers` of `mcp.json`, None when there are none or the file is unusable.
    pub fn mcp_servers(&self) -> Option<Map<String, Value>> {
        self.read_mcp_servers().filter(|servers| !servers.is_empty())
    }

    fn read_mcp_servers(&self) -> Option<Map<String, Value>> {
        let text = self.read("mcp.json", true)?;
        match parse_mcp(&text) {
            Ok(servers) => {
                if let Some(secrets) = &self.history_secrets {
                    secrets.remember_mcp_credentials(&servers);
                }
                Some(servers)
            }
            Err(why) => {
                self.warn("mcp.json", &why);
                None
            }
        }
    }

    /// The file's text, when it is there, small, and private; a warning (once) when it is there and not usable.
    fn read(&self, name: &'static str, report: bool) -> Option<String> {
        match read_private(&self.root.join(name)) {
            Ok(text) => {
                if report {
                    self.clear(name);
                }
                text
            }
            Err(why) => {
                if report {
                    self.warn(name, &why);
                }
                None
            }
        }
    }

    fn warn(&self, name: &'static str, why: &str) {
        let first = self.warned.lock().map(|mut w| w.insert(name)).unwrap_or(false);
        if first {
            eprintln!(
                "nexus-host: ignoring {} (nothing in it is used): {why}.",
                self.root.join(name).display()
            );
        }
    }

    fn clear(&self, name: &'static str) {
        if let Ok(mut warned) = self.warned.lock() {
            warned.remove(name);
        }
    }
}

/// Whether `agent` signed in on this machine itself: a non-empty `auth.json` in its profile folder, `$<var>` when `env`
/// sets it, else `$HOME/<dir>` (Codex: `$CODEX_HOME`, else `~/.codex`). The file is only looked at, never read.
fn device_signed_in(agent: SessionAgent, env: &HashMap<String, String>) -> bool {
    let Some(profile) = agent.coding().map(|agent| &agent.entry().profile) else {
        return false;
    };
    let set = |name: &str| env.get(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let folder = profile
        .var
        .and_then(set)
        .or_else(|| set("HOME").map(|home| home.join(profile.dir)));
    folder.is_some_and(|folder| {
        std::fs::metadata(folder.join("auth.json")).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    })
}

/// A private file's text: None when it is not there, and why when it is there and not usable.
fn read_private(path: &Path) -> Result<Option<String>, String> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("it cannot be opened ({})", error.kind())),
    };
    // The opened file's own mode, so it cannot change between the check and the read.
    let meta = file.metadata().map_err(|_| "it cannot be inspected")?;
    if !meta.is_file() {
        return Err("it is not a regular file".into());
    }
    if let Some(mode) = crate::files::permission_bits(&meta).filter(|mode| mode & 0o077 != 0) {
        return Err(format!(
            "other users can read it (mode {:o}); run `chmod 600 {}`",
            mode & 0o777,
            path.display()
        ));
    }
    if meta.len() > MAX_BYTES {
        return Err("it is too big".into());
    }
    let mut text = String::new();
    file.by_ref()
        .take(MAX_BYTES)
        .read_to_string(&mut text)
        .map_err(|_| "it is not text")?;
    Ok(Some(text))
}

/// The allowed `KEY=VALUE` lines of an `agent.env`; the last of a repeated key wins, as in a shell.
fn parse_env(text: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !is_agent_env_key(key) {
            continue;
        }
        let value = unquote(value.trim());
        if value.is_empty() {
            continue;
        }
        found.retain(|(k, _)| k != key);
        found.push((key.to_string(), value.to_string()));
    }
    found
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
            return inner;
        }
    }
    value
}

/// `mcp.json`'s servers as Codex's `-c` overrides: `mcp_servers.<name>={command=…,args=[…]}` or `{url=…}`. JSON's
/// strings and arrays of strings are TOML's too. A server Codex could not take whole is left out: a name that is not a
/// TOML bare key, neither a command nor a URL, or an `env` or `headers` of its own (their values would be on the
/// command line, and Codex's way to read them from the environment needs names the file does not give).
fn codex_overrides(servers: &Map<String, Value>) -> Vec<String> {
    let mut overrides = Vec::new();
    for (name, server) in servers {
        let bare = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        let has = |field: &str| {
            server
                .get(field)
                .is_some_and(|v| v.as_object().is_none_or(|o| !o.is_empty()))
        };
        if !bare || has("env") || has("headers") {
            continue;
        }
        if let Some(command) = server.get("command").and_then(Value::as_str) {
            let listed = server.get("args").and_then(Value::as_array);
            let args: Vec<&str> = listed.into_iter().flatten().filter_map(Value::as_str).collect();
            if listed.is_some_and(|listed| listed.len() != args.len()) {
                continue;
            }
            let forwards_memory =
                nexus_workbench::mcp_servers::codex_memory::is_nexus_command(command, args.first().copied());
            let env_vars: Vec<_> = FENCE_VARS
                .into_iter()
                .chain(forwards_memory.then_some(nexus_agent_memory::tools::SHARING_ENV))
                .collect();
            // The fence's variables, when the agent has them (a name Codex does not find is passed as nothing).
            overrides.push(format!(
                "mcp_servers.{name}={{command={},args={},env_vars={}}}",
                json!(command),
                json!(args),
                json!(env_vars)
            ));
        } else if let Some(url) = server.get("url").and_then(Value::as_str) {
            overrides.push(format!("mcp_servers.{name}={{url={}}}", json!(url)));
        }
    }
    overrides
}

/// A native session's fence, as the agent gets it in its environment.
const FENCE_VARS: [&str; 2] = [nexus_client::fence::SESSION_VAR, nexus_client::fence::TOKEN_VAR];

/// The `mcpServers` of an `mcp.json`, or why it is not one.
fn parse_mcp(text: &str) -> Result<Map<String, Value>, String> {
    let value: Value = serde_json::from_str(text).map_err(|_| "it is not JSON".to_string())?;
    let servers = value
        .get("mcpServers")
        .and_then(Value::as_object)
        .ok_or_else(|| "it has no \"mcpServers\" object".to_string())?;
    if let Some((name, _)) = servers.iter().find(|(_, server)| !server.is_object()) {
        return Err(format!("server \"{name}\" is not an object"));
    }
    Ok(servers.clone())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// Claude's plan sign-in, as its `nexus-agents` entry names it.
    const CLAUDE_TOKEN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

    /// The keys `agent.env` gives, as they were when they were a list here.
    #[test]
    fn the_allowed_keys_are_the_plan_sign_ins_and_githubs() {
        assert_eq!(plan_credentials(), vec![CLAUDE_TOKEN]);
        for key in [CLAUDE_TOKEN, "GH_TOKEN", "GITHUB_TOKEN"] {
            assert!(is_agent_env_key(key), "{key}");
        }
        for key in ["OPENAI_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CODEX_HOME", ""] {
            assert!(!is_agent_env_key(key), "{key}");
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nh-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn write(dir: &Path, name: &str, text: &str, mode: u32) {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("{e}"));
        crate::files::chmod(&path, mode).unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn hook_env_keeps_github_keys_and_drops_plan_sign_ins_from_both_sources() {
        let dir = tempfile::tempdir().expect("create hook test directory");
        let plan_keys = plan_credentials();
        assert!(!plan_keys.is_empty());
        let mut file = String::new();
        let mut base = HashMap::new();
        for key in &plan_keys {
            file.push_str(key);
            file.push_str("=fake-file-plan\n");
            base.insert((*key).into(), "fake-host-plan".into());
        }
        file.push_str("GH_TOKEN=fake-gh\nGITHUB_TOKEN=fake-github\n");
        write(dir.path(), "agent.env", &file, 0o600);
        let api_keys = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];
        base.extend(api_keys.map(|key| (key.into(), "fake-host-api".into())));

        let files = AgentFiles::new(dir.path().to_path_buf());
        let env: HashMap<_, _> = files.hook_env(|| base).expect("hook is ready").into_iter().collect();
        for key in plan_keys {
            assert!(!env.contains_key(key), "hook received {key}");
        }
        assert!(env.get("GH_TOKEN").is_some_and(|value| value == "fake-gh"));
        assert!(env.get("GITHUB_TOKEN").is_some_and(|value| value == "fake-github"));
        for key in api_keys {
            assert!(env.get(key).is_some_and(|value| value == "fake-host-api"));
        }
    }

    fn started(
        files: &AgentFiles,
        agent: SessionAgent,
        via: Via,
        own_login: bool,
    ) -> (Vec<String>, HashMap<String, String>) {
        let (mut args, mut env) = (vec!["-p".to_string()], HashMap::new());
        files.apply(agent, via, own_login, &mut args, &mut env);
        (args, env)
    }

    #[test]
    fn keyed_launch_checks_empty_missing_and_invalid_host_mcp_config() {
        let dir = folder("keyed-mcp-config");
        let files = AgentFiles::new(dir.clone());
        let mut args = Vec::new();
        let mut native = nexus_workbench::local_provider::NativeMcp::default();
        let clear = native.clone();
        files
            .apply_local_mcp(SessionAgent::Claude, &mut args, &mut native)
            .expect("missing");
        assert_eq!(native, clear);

        write(&dir, "mcp.json", r#"{"mcpServers":{}}"#, 0o600);
        files
            .apply_local_mcp(SessionAgent::Claude, &mut args, &mut native)
            .expect("empty");
        assert_eq!(native, clear);
        assert!(args.is_empty());

        write(&dir, "mcp.json", "invalid", 0o600);
        files
            .apply_local_mcp(SessionAgent::Claude, &mut args, &mut native)
            .expect("invalid");
        let mut unresolved = clear;
        unresolved.unresolved();
        assert_eq!(native, unresolved);

        // A file others can read. Windows has no mode for that.
        if cfg!(unix) {
            write(&dir, "mcp.json", r#"{"mcpServers":{}}"#, 0o644);
            let mut native = nexus_workbench::local_provider::NativeMcp::default();
            files
                .apply_local_mcp(SessionAgent::Claude, &mut args, &mut native)
                .expect("not private");
            assert_eq!(native, unresolved);
            assert!(args.is_empty());
        }
        std::fs::remove_dir_all(dir).expect("clean fixture");
    }

    #[test]
    fn keyed_launch_refuses_a_native_stdio_server_that_declares_the_key() {
        let dir = folder("keyed-mcp-collision");
        let files = AgentFiles::new(dir.clone());
        let mut args = Vec::new();
        let mut native = nexus_workbench::local_provider::NativeMcp::default();
        for (agent, variable, declaration) in [
            (
                SessionAgent::Claude,
                "ANTHROPIC_API_KEY",
                json!({"env": {"ANTHROPIC_API_KEY": ""}}),
            ),
            (
                SessionAgent::Codex,
                nexus_client::agents::CODEX_KEY_ENV,
                json!({"env_vars": [nexus_client::agents::CODEX_KEY_ENV]}),
            ),
        ] {
            let mut entry = declaration;
            entry["command"] = json!("native-db");
            let text = json!({"mcpServers": {"native-db": entry}}).to_string();
            write(&dir, "mcp.json", &text, 0o600);
            let error = files
                .apply_local_mcp(agent, &mut args, &mut native)
                .expect_err("key collision");
            assert!(error.contains(variable));
            assert!(args.is_empty());
        }
        std::fs::remove_dir_all(dir).expect("clean fixture");
    }

    #[test]
    fn reads_only_the_allowed_keys() {
        let text = "# from the app\n\nCLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-a\nexport GH_TOKEN=\"ghp_b\"\n\
                    AWS_SECRET_ACCESS_KEY=nope\nGITHUB_TOKEN='ghp_c'\nno equals sign\nGH_TOKEN=ghp_d\nEMPTY=\n";
        let mut found = parse_env(text);
        found.sort();
        assert_eq!(
            found,
            vec![
                ("CLAUDE_CODE_OAUTH_TOKEN".to_string(), "sk-ant-oat01-a".to_string()),
                ("GH_TOKEN".to_string(), "ghp_d".to_string()),
                ("GITHUB_TOKEN".to_string(), "ghp_c".to_string()),
            ]
        );
        assert!(parse_env("GH_TOKEN=\n").is_empty());
    }

    /// The Claude token goes only to Claude, on the plan, on its own login; GitHub's goes everywhere.
    #[test]
    fn the_claude_token_goes_only_where_the_plan_runs() {
        let dir = folder("routes");
        write(
            &dir,
            "agent.env",
            "CLAUDE_CODE_OAUTH_TOKEN=tok\nGH_TOKEN=gh\nOTHER=x\n",
            0o600,
        );
        let files = AgentFiles::new(dir.clone());
        let has = |env: &HashMap<String, String>, key: &str| env.contains_key(key);

        let (_, env) = started(&files, SessionAgent::Claude, Via::Subscription, true);
        assert!(has(&env, CLAUDE_TOKEN) && has(&env, "GH_TOKEN") && !has(&env, "OTHER"));

        let (_, env) = started(&files, SessionAgent::Claude, Via::Nexus, true);
        assert!(!has(&env, CLAUDE_TOKEN) && has(&env, "GH_TOKEN"));

        let (_, env) = started(&files, SessionAgent::Claude, Via::Subscription, false);
        assert!(!has(&env, CLAUDE_TOKEN) && has(&env, "GH_TOKEN"));

        let (_, env) = started(&files, SessionAgent::Codex, Via::Subscription, true);
        assert!(!has(&env, CLAUDE_TOKEN) && has(&env, "GH_TOKEN"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_read_is_refused_whole_and_a_fix_applies_at_once() {
        let dir = folder("mode");
        write(&dir, "agent.env", "GH_TOKEN=gh\n", 0o640);
        let files = AgentFiles::new(dir.clone());
        assert!(
            started(&files, SessionAgent::Claude, Via::Subscription, true)
                .1
                .is_empty()
        );
        write(&dir, "agent.env", "GH_TOKEN=gh\n", 0o644);
        assert!(files.agent_env().is_empty());
        // Fixed: read fresh, with no restart.
        write(&dir, "agent.env", "GH_TOKEN=new\n", 0o600);
        assert_eq!(files.agent_env(), vec![("GH_TOKEN".to_string(), "new".to_string())]);
        // Removed: nothing.
        let _ = std::fs::remove_file(dir.join("agent.env"));
        assert!(files.agent_env().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_gives_nothing() {
        let dir = folder("missing");
        let files = AgentFiles::new(dir.clone());
        let (args, env) = started(&files, SessionAgent::Claude, Via::Subscription, true);
        assert_eq!((args, env.len()), (vec!["-p".to_string()], 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What Codex can take whole goes; anything that would put a secret on the command line, or is not TOML, stays out.
    #[test]
    fn codex_takes_the_servers_it_can_read_without_secrets() {
        let servers = parse_mcp(
            r#"{"mcpServers":{
                "browser":{"command":"npx","args":["-y","@playwright/mcp@0.0.84","--output-dir",".nexus/artifacts"]},
                "docs":{"type":"http","url":"https://docs.example/mcp"},
                "quoted":{"command":"say \"hi\""},
                "keyed":{"command":"tool","env":{"KEY":"secret"}},
                "headed":{"url":"https://x.example","headers":{"Authorization":"Bearer secret"}},
                "empty-env":{"command":"ok","env":{}},
                "bad name":{"command":"tool"},
                "odd-args":{"command":"tool","args":["a",1]},
                "nothing":{}
            }}"#,
        )
        .unwrap_or_default();
        let mut found = codex_overrides(&servers);
        found.sort();
        assert_eq!(
            found,
            vec![
                r#"mcp_servers.browser={command="npx",args=["-y","@playwright/mcp@0.0.84","--output-dir",".nexus/artifacts"],env_vars=["NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]}"#,
                r#"mcp_servers.docs={url="https://docs.example/mcp"}"#,
                r#"mcp_servers.empty-env={command="ok",args=[],env_vars=["NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]}"#,
                r#"mcp_servers.quoted={command="say \"hi\"",args=[],env_vars=["NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]}"#,
            ]
        );
        assert!(found.iter().all(|line| !line.contains("secret")));
    }

    /// Since 2026-12-16 a cloud machine no longer refuses Codex on a ChatGPT plan: the launch waits for the machine's
    /// own sign-in instead ([`AgentFiles::lacks_device_sign_in`]). This was the refusal's test.
    #[test]
    fn a_cloud_machine_lets_codex_start_on_a_chatgpt_plan() {
        let dir = folder("plan");
        let files = AgentFiles::new(dir.clone());
        assert_eq!(
            files.launch_refusal(SessionAgent::Codex, Via::Subscription),
            None,
            "a server is the person's"
        );
        write(&dir, "cloud.json", r#"{"machineId":"bx_1"}"#, 0o600);
        assert_eq!(files.launch_refusal(SessionAgent::Codex, Via::Subscription), None);
        assert_eq!(files.launch_refusal(SessionAgent::Codex, Via::Nexus), None);
        assert_eq!(files.launch_refusal(SessionAgent::Claude, Via::Subscription), None);
        assert_eq!(files.launch_refusal(SessionAgent::Nexus, Via::Subscription), None);
        assert_eq!(plan_credential(SessionAgent::Claude), Some(CLAUDE_TOKEN));
        assert_eq!(plan_credential(SessionAgent::Codex), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Codex on the plan waits for its own `auth.json` on a cloud machine, in `$CODEX_HOME` or else `~/.codex`. Team API,
    /// Claude and a person's own server never wait for it. A switch is refused until the machine is signed in.
    #[test]
    fn codex_on_the_plan_waits_for_its_own_sign_in_on_a_cloud_machine() {
        let dir = folder("device");
        let files = AgentFiles::new(dir.clone());
        let home = dir.join("home");
        let env = HashMap::from([("HOME".to_string(), home.display().to_string())]);
        let lacks = |agent, via, env: &HashMap<String, String>| files.lacks_device_sign_in(agent, via, env);
        assert!(
            !lacks(SessionAgent::Codex, Via::Subscription, &env),
            "a server is the person's"
        );

        write(&dir, "cloud.json", r#"{"machineId":"bx_1"}"#, 0o600);
        assert!(lacks(SessionAgent::Codex, Via::Subscription, &env));
        assert!(!lacks(SessionAgent::Codex, Via::Nexus, &env));
        assert!(!lacks(SessionAgent::Claude, Via::Subscription, &env));
        let switch = |agent, via, env: &HashMap<String, String>| {
            let target = nexus_workbench::agent_switch::AgentSwitch {
                expected_agent: SessionAgent::Claude,
                agent,
                via,
                model: None,
                effort: None,
                account: None,
                fast: false,
            };
            files.switch_refusal(&target, env)
        };
        let refused = switch(SessionAgent::Codex, Via::Subscription, &env).unwrap_or_default();
        assert!(
            refused.contains("not signed in") && refused.contains("Team API"),
            "{refused}"
        );
        assert_eq!(switch(SessionAgent::Codex, Via::Nexus, &env), None);

        // An empty file is no sign-in.
        let codex = home.join(".codex");
        std::fs::create_dir_all(&codex).unwrap_or_else(|e| panic!("{e}"));
        write(&codex, "auth.json", "", 0o600);
        assert!(lacks(SessionAgent::Codex, Via::Subscription, &env));
        write(&codex, "auth.json", r#"{"tokens":{}}"#, 0o600);
        assert!(!lacks(SessionAgent::Codex, Via::Subscription, &env));
        assert_eq!(switch(SessionAgent::Codex, Via::Subscription, &env), None);

        // A set CODEX_HOME is where Codex looks, not ~/.codex.
        let moved = dir.join("moved");
        let mut elsewhere = env.clone();
        elsewhere.insert("CODEX_HOME".into(), moved.display().to_string());
        assert!(lacks(SessionAgent::Codex, Via::Subscription, &elsewhere));
        std::fs::create_dir_all(&moved).unwrap_or_else(|e| panic!("{e}"));
        write(&moved, "auth.json", "{}", 0o600);
        assert!(!lacks(SessionAgent::Codex, Via::Subscription, &elsewhere));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// On a cloud machine an agent's `nexus` is signed in with the machine's key, through a private file under `run/`.
    /// A server, a set `NEXUS_CONFIG` and the person's own sign-in on the machine are left as they are.
    #[test]
    fn a_cloud_machine_signs_the_agents_nexus_cli_in() {
        let dir = folder("cli");
        let home = dir.join("home");
        let files = AgentFiles::new(dir.join("host"));
        let launch = |files: &AgentFiles, token: &str| {
            let mut env = HashMap::from([("HOME".to_string(), home.to_string_lossy().into_owned())]);
            files.nexus_cli("https://gw.test/", token, &mut env);
            env
        };
        assert!(
            !launch(&files, "nk_1").contains_key("NEXUS_CONFIG"),
            "a server is the person's"
        );

        let _ = std::fs::create_dir_all(dir.join("host"));
        write(&dir.join("host"), "cloud.json", r#"{"machineId":"bx_1"}"#, 0o600);
        let env = launch(&files, "nk_1");
        let path = dir.join("host/run/nexus-cli.json");
        // As paths: Windows reads `/` and `\` alike.
        assert_eq!(env.get("NEXUS_CONFIG").map(PathBuf::from), Some(path.clone()));
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_default()).unwrap_or_default();
        assert_eq!(
            (saved["url"].as_str(), saved["apiKey"].as_str()),
            (Some("https://gw.test"), Some("nk_1"))
        );
        assert!(saved.get(CLI_REDACTION_FIELD).is_none(), "off by default");
        let mode = std::fs::metadata(&path)
            .ok()
            .and_then(|m| crate::files::permission_bits(&m))
            .map(|mode| mode & 0o777);
        assert_eq!(mode, cfg!(unix).then_some(0o600));

        // The CLI's own fields stay, and a replaced key applies to the next start.
        let mut kept = saved.clone();
        kept["chatSession"] = json!("chat_1");
        std::fs::write(&path, kept.to_string()).unwrap_or_else(|e| panic!("{e}"));
        launch(&files, "nk_2");
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_default()).unwrap_or_default();
        assert_eq!(
            (saved["apiKey"].as_str(), saved["chatSession"].as_str()),
            (Some("nk_2"), Some("chat_1"))
        );

        let mut set = HashMap::from([("NEXUS_CONFIG".to_string(), "/elsewhere.json".to_string())]);
        files.nexus_cli("https://gw.test", "nk_3", &mut set);
        assert_eq!(set["NEXUS_CONFIG"], "/elsewhere.json");

        let _ = std::fs::create_dir_all(home.join(".nexus/factory"));
        write(
            &home.join(".nexus/factory"),
            "config.json",
            r#"{"url":"https://gw.test","apiKey":"nk_own"}"#,
            0o600,
        );
        assert!(
            !launch(&files, "nk_4").contains_key("NEXUS_CONFIG"),
            "the person's own sign-in wins"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// With the host's opt-in and its known secret values, the agent's `nexus` config names the host's folder, so the
    /// CLI has the host redact its writes. Without either, or once turned off, the field is not there.
    #[test]
    fn the_agents_nexus_cli_names_the_host_for_redaction_only_when_turned_on() {
        let dir = folder("cli-redaction");
        let root = dir.join("host");
        let _ = std::fs::create_dir_all(&root);
        write(&root, "cloud.json", r#"{"machineId":"bx_1"}"#, 0o600);
        let home = dir.join("home").to_string_lossy().into_owned();
        let saved = |files: &AgentFiles| {
            let mut env = HashMap::from([("HOME".to_string(), home.clone())]);
            files.nexus_cli("https://gw.test", "nk_1", &mut env);
            let text = std::fs::read_to_string(root.join(CLI_CONFIG_PATH)).unwrap_or_default();
            serde_json::from_str::<Value>(&text).unwrap_or_default()
        };
        let secrets = Some(HistorySecrets::default());

        let on = AgentFiles::new(root.clone())
            .with_history_secrets(secrets.clone())
            .with_cli_redaction(true);
        assert_eq!(saved(&on)[CLI_REDACTION_FIELD], json!(root.to_string_lossy()));
        assert_eq!(saved(&on)["apiKey"], "nk_1");

        let off = AgentFiles::new(root.clone()).with_history_secrets(secrets);
        assert!(saved(&off).get(CLI_REDACTION_FIELD).is_none(), "turned off");
        let unknown = AgentFiles::new(root.clone()).with_cli_redaction(true);
        assert!(saved(&unknown).get(CLI_REDACTION_FIELD).is_none(), "no known values");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_json_is_added_for_claude_and_codex() {
        let dir = folder("mcp");
        let servers =
            r#"{"mcpServers":{"playwright":{"type":"stdio","command":"npx","args":["@playwright/mcp@latest"]}}}"#;
        write(&dir, "mcp.json", servers, 0o600);
        let files = AgentFiles::new(dir.clone());
        let (args, _) = started(&files, SessionAgent::Claude, Via::Nexus, true);
        assert_eq!(args.len(), 2);
        let config = args[0].strip_prefix("--mcp-config=").unwrap_or_default();
        let config: Value = serde_json::from_str(config).unwrap_or_default();
        assert_eq!(config["mcpServers"]["playwright"]["command"], "npx");
        assert_eq!(args[1], "-p");
        assert_eq!(files.mcp_names(), vec!["playwright".to_string()]);
        // Codex gets the same server as an override before `app-server`.
        let (mut args, mut env) = (
            vec!["-c".to_string(), "x=1".to_string(), "app-server".to_string()],
            HashMap::new(),
        );
        files.apply(SessionAgent::Codex, Via::Nexus, true, &mut args, &mut env);
        assert_eq!(
            args,
            vec![
                "-c",
                "x=1",
                "-c",
                r#"mcp_servers.playwright={command="npx",args=["@playwright/mcp@latest"],env_vars=["NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]}"#,
                "app-server"
            ]
        );

        for bad in ["not json", "{}", r#"{"mcpServers":{"a":1}}"#, r#"{"mcpServers":{}}"#] {
            write(&dir, "mcp.json", bad, 0o600);
            assert_eq!(
                started(&files, SessionAgent::Claude, Via::Nexus, true).0,
                vec!["-p".to_string()]
            );
        }
        // A file others can read. Windows has no mode for that.
        if cfg!(unix) {
            write(&dir, "mcp.json", servers, 0o644);
            assert_eq!(
                started(&files, SessionAgent::Claude, Via::Nexus, true).0,
                vec!["-p".to_string()]
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The person's own servers: each stdio one gets the fence after its own names; nothing else changes.
    #[test]
    fn codex_hands_the_fence_to_the_persons_own_stdio_servers() {
        use nexus_workbench::mcp_servers::codex_memory::env_overrides;
        let vars = FENCE_VARS.map(str::to_owned);
        let found = env_overrides(
            r#"
            model = "gpt-5"
            [mcp_servers.nexus]
            command = "nexus"
            args = ["mcp"]
            env = { NEXUS_TEAM = "core" }
            [mcp_servers.keyed]
            command = "tool"
            env_vars = ["KEY", { name = "OTHER", source = "local" }]
            [mcp_servers.done]
            command = "tool"
            env_vars = ["NEXUS_FENCING_TOKEN", "NEXUS_CLOUD_SESSION"]
            [mcp_servers.half]
            command = "tool"
            env_vars = ["NEXUS_CLOUD_SESSION"]
            [mcp_servers.docs]
            url = "https://docs.example/mcp"
            [mcp_servers."dotted.name"]
            command = "tool"
            [mcp_servers.odd]
            command = "tool"
            env_vars = [1]
            "#,
            &vars,
        );
        assert_eq!(
            found,
            vec![
                (
                    "half".to_string(),
                    r#"mcp_servers.half.env_vars=["NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]"#.to_string()
                ),
                (
                    "keyed".to_string(),
                    r#"mcp_servers.keyed.env_vars=["KEY",{name="OTHER",source="local"},"NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]"#
                        .to_string()
                ),
                (
                    "nexus".to_string(),
                    r#"mcp_servers.nexus.env_vars=["NEXUS_CLOUD_SESSION","NEXUS_FENCING_TOKEN"]"#.to_string()
                ),
            ]
        );
        for nothing in ["not toml [", "model = \"x\"", "mcp_servers = 1"] {
            assert!(env_overrides(nothing, &vars).is_empty(), "{nothing}");
        }
    }

    /// Outside a native session the person's Codex servers are left alone: no fence, no override.
    #[test]
    fn codex_overrides_the_persons_servers_only_inside_a_native_session() {
        let dir = folder("codex-plain");
        let codex = dir.join("codex");
        let _ = std::fs::create_dir_all(&codex);
        write(
            &codex,
            "config.toml",
            "[mcp_servers.nexus]\ncommand = \"nexus\"\n",
            0o644,
        );
        let files = AgentFiles::new(dir.clone());
        let (mut args, mut env) = (
            vec!["app-server".to_string()],
            HashMap::from([("CODEX_HOME".to_string(), codex.display().to_string())]),
        );
        files.apply(SessionAgent::Codex, Via::Nexus, true, &mut args, &mut env);
        assert_eq!(args, vec!["app-server".to_string()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The environment Codex 0.166 (the cloud image's) starts a stdio MCP server with: its few defaults and the
    /// variables the server's `env_vars` names, from Codex's own environment, then the server's `env`
    /// (codex-rs/rmcp-client/src/utils.rs, `create_env_for_mcp_server`). The server's table is the person's
    /// `config.toml` with each `-c key=value` written at its dotted path on top (codex-rs/config/src/overrides.rs).
    fn codex_server_env(
        config: &str,
        args: &[String],
        agent_env: &HashMap<String, String>,
        server: &str,
    ) -> Option<HashMap<String, String>> {
        const DEFAULTS: [&str; 11] = [
            "HOME",
            "LOGNAME",
            "PATH",
            "SHELL",
            "USER",
            "__CF_USER_TEXT_ENCODING",
            "LANG",
            "LC_ALL",
            "TERM",
            "TMPDIR",
            "TZ",
        ];
        let mut root = toml::Value::Table(config.parse::<toml::Table>().ok()?);
        for pair in args.windows(2).filter(|w| w[0] == "-c").map(|w| &w[1]) {
            let (path, value) = pair.split_once('=')?;
            let value = format!("v={value}").parse::<toml::Table>().ok()?.remove("v")?;
            let mut at = &mut root;
            let parts: Vec<&str> = path.split('.').collect();
            for part in &parts[..parts.len() - 1] {
                at = at
                    .as_table_mut()?
                    .entry(part.to_string())
                    .or_insert_with(|| toml::Value::Table(toml::Table::new()));
            }
            at.as_table_mut()?.insert(parts[parts.len() - 1].to_string(), value);
        }
        let table = root.get("mcp_servers")?.get(server)?.as_table()?;
        table.get("command")?;
        let listed = table
            .get("env_vars")
            .and_then(toml::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let names = listed
            .iter()
            .filter_map(|entry| entry.as_str().or_else(|| entry.get("name")?.as_str()))
            .map(String::from);
        let mut env: HashMap<String, String> = DEFAULTS
            .iter()
            .map(|name| name.to_string())
            .chain(names)
            .filter_map(|name| agent_env.get(&name).map(|value| (name, value.clone())))
            .collect();
        for (key, value) in table.get("env").and_then(toml::Value::as_table).into_iter().flatten() {
            env.insert(key.clone(), value.as_str()?.to_string());
        }
        Some(env)
    }

    /// Inside a native session, `nexus mcp` gets the fence under every agent this host starts on a cloud
    /// machine, from `mcp.json` and from the agent's own configuration alike.
    #[test]
    fn the_fence_reaches_nexus_mcp_under_each_agent() {
        let dir = folder("fence");
        let codex = dir.join("codex");
        let _ = std::fs::create_dir_all(&codex);
        // `nexus mcp` as `mcp.json` names it, and as the person added it to Codex (`codex mcp add nexus -- nexus mcp`).
        write(
            &dir,
            "mcp.json",
            r#"{"mcpServers":{"nexus_tools":{"command":"nexus","args":["mcp"]}}}"#,
            0o600,
        );
        let config = "[mcp_servers.nexus]\ncommand = \"nexus\"\nargs = [\"mcp\"]\nenv_vars = [\"NEXUS_TEAM\"]\n";
        write(&codex, "config.toml", config, 0o644);
        let files = AgentFiles::new(dir.clone());
        // The agent's environment, as the host builds it for a native session (src/gateway.rs).
        let agent_env = || {
            HashMap::from([
                ("HOME".to_string(), "/home/me".to_string()),
                ("PATH".to_string(), "/usr/bin".to_string()),
                ("CODEX_HOME".to_string(), codex.display().to_string()),
                ("NEXUS_TEAM".to_string(), "core".to_string()),
                ("UNRELATED".to_string(), "x".to_string()),
                (nexus_agent_memory::tools::SHARING_ENV.into(), "off".into()),
                (nexus_client::fence::SESSION_VAR.to_string(), "cs_abc".to_string()),
                (nexus_client::fence::TOKEN_VAR.to_string(), "7".to_string()),
            ])
        };
        let fenced = |env: &HashMap<String, String>| {
            env.get(nexus_client::fence::SESSION_VAR).map(String::as_str) == Some("cs_abc")
                && env.get(nexus_client::fence::TOKEN_VAR).map(String::as_str) == Some("7")
        };

        // Codex: a filtered environment, so the fence is named in each server's `env_vars`.
        let (mut args, mut env) = (vec!["app-server".to_string()], agent_env());
        files.apply(SessionAgent::Codex, Via::Nexus, true, &mut args, &mut env);
        for server in ["nexus_tools", "nexus"] {
            let got = codex_server_env(config, &args, &env, server).unwrap_or_default();
            assert!(fenced(&got), "Codex's {server}: {got:?} from {args:?}");
            assert_eq!(
                got.get(nexus_agent_memory::tools::SHARING_ENV).map(String::as_str),
                Some("off")
            );
            assert!(!got.contains_key("UNRELATED"), "Codex still filters: {got:?}");
        }
        // The person's own names stay.
        let own = codex_server_env(config, &args, &env, "nexus").unwrap_or_default();
        assert_eq!(own.get("NEXUS_TEAM").map(String::as_str), Some("core"));
        // Without the overrides, Codex's `nexus mcp` would get no fence: the gap this closes.
        let bare = codex_server_env(config, &[], &env, "nexus").unwrap_or_default();
        assert!(!fenced(&bare), "{bare:?}");

        // Claude Code: `mcp.json` comes as `--mcp-config`, and a stdio server starts with Claude Code's whole
        // environment, as does a server of the person's own Claude configuration.
        let (args, env) = started(&files, SessionAgent::Claude, Via::Nexus, true);
        let mut env = env;
        env.extend(agent_env());
        let config = args[0].strip_prefix("--mcp-config=").unwrap_or_default();
        let config: Value = serde_json::from_str(config).unwrap_or_default();
        assert_eq!(config["mcpServers"]["nexus_tools"]["args"], json!(["mcp"]));
        assert!(config["mcpServers"]["nexus_tools"].get("env").is_none());
        assert!(fenced(&env));

        // Nexus's own agent gets no files: it starts with the host's environment and the fence (src/gateway.rs),
        // and starts its stdio servers with all of it.
        assert!(fenced(&agent_env()));
        // OpenCode takes servers through ACP. The app relay passes the fence to the launcher.
        let (mut args, mut env) = (vec!["acp".to_string()], agent_env());
        files.apply(SessionAgent::Opencode, Via::Nexus, true, &mut args, &mut env);
        assert_eq!(args, vec!["acp".to_string()]);
        assert_eq!(env, agent_env());
        assert!(nexus_workbench::mcp_servers::in_session(SessionAgent::Opencode));
        // Antigravity never runs a native session: a cloud machine refuses its plan.
        write(&dir, "cloud.json", r#"{"machineId":"bx_1"}"#, 0o600);
        assert!(
            files
                .launch_refusal(SessionAgent::Antigravity, Via::Subscription)
                .is_some()
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
