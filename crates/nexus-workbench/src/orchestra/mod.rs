//! The app's loopback MCP server, `nexus_app` (desktop-linked-sessions.md, "The server", "Injection into each agent"
//! and "Tools"), PR 4.3: the tools a Claude Code or Codex session calls to start, message, wait for, list and stop
//! linked sessions, over the core in [`crate::linked`]. One server per [`Workbench`], bound on 127.0.0.1 the first time
//! a session with orchestration on starts ([`http`]); one grant per run of an agent ([`grant`]); the tools themselves
//! ([`tools`]). [`Workbench::start`] adds the server to the agent's arguments and environment ([`inject`]) between
//! the host's launch and the spawn, so no host changes for it. The side pane's browser tools become a
//! second toolset here later.

pub mod actions;
pub(crate) use actions::redact_arguments;
pub mod grant;
pub mod handed_subsessions;
pub mod http;
pub(crate) use http::{CREW_INSTRUCTIONS, REPORT_INSTRUCTIONS, TERMINAL_INSTRUCTIONS};
pub mod bot_memory;
pub mod bots;
mod inbox_tools;
pub mod keep_awake;
mod list_projects;
mod read_session_result;
pub mod tools;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::event::{SessionAgent, WbEvent};
use crate::harness::{AppTools, harness};
use crate::process::Spawn;
use crate::store::ThreadRecord;
use crate::{Live, Workbench};
pub use grant::{AppActions, Grant, Toolsets};

/// The server's name in the agents' configs, and in their tool names (`mcp__nexus_app__start_session`). Settings
/// refuses a server of its own under it.
pub const SERVER: &str = "nexus_app";

/// The app tool's bare name in session logs. Older logs can omit the server.
pub(crate) fn logged_app_tool(name: &str) -> Option<&str> {
    if let Some(qualified) = name.strip_prefix("mcp__") {
        let (server, tool) = qualified.split_once("__")?;
        (server == SERVER).then_some(tool)
    } else if let Some((server, tool)) = name.split_once(['.', '/']) {
        (server == SERVER).then_some(tool)
    } else {
        Some(name)
    }
}

/// Whether Claude Code's approval names a Nexus terminal tool that can execute commands.
pub(crate) fn claude_terminal_operation(tool: &str) -> Option<&str> {
    tool.strip_prefix("mcp__")
        .and_then(|qualified| qualified.split_once("__"))
        .filter(|(server, name)| *server == SERVER && crate::terminal::EXECUTION_TOOLS.contains(name))
        .and_then(|(_, name)| name.strip_prefix("terminal_"))
}

/// The variable that carries the run's token to the agent. Never in its arguments.
pub const TOKEN_VAR: &str = nexus_credentials::loopback_grant::ORCHESTRA_ENV;
/// The variable that carries the run's send token ([`Grant::send_token`]): in the agent's environment and in each
/// terminal command the agent wrote. It lets `nexus sessions send` speak as the session, and nothing else.
pub const SEND_TOKEN_VAR: &str = "NEXUS_SESSION_SEND_TOKEN";
/// What a host that serves these tools says in its hello (`HostInfo::features`).
pub const FEATURE: &str = "orchestration";
/// What a core that sends the crew's controls says beside [`FEATURE`]: each session's halt, its crew's pause, its
/// background work and its depth limit, and Stop on a lead that runs nothing. An app hides the switch and those
/// controls from a host without it.
pub const CONTROLS_FEATURE: &str = "orchestration-controls";

/// A local desktop service supports reloading the saved bounds from its own settings.
pub const LIMITS_FEATURE: &str = "linked-session-limits";
/// The reload also applies the limit on wake-ups from watched commands.
pub const WATCH_NOTICE_LIMIT_FEATURE: &str = "watch-notice-limit";
pub const RELOAD_LIMITS_CALL: &str = "host_reload_linked_limits";
/// How long an agent lets one call run: past the longest wait (600 s).
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(660);
/// Claude Code's limit on one MCP call, in milliseconds, for every server of the run.
const TIMEOUT_VAR: &str = "MCP_TOOL_TIMEOUT";
/// The largest `.mcp.json` read: a larger one counts as naming the server.
const MAX_MCP_JSON: u64 = 1024 * 1024;

/// The server's deadlines and its keep-alive. The tests shorten them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// A request's headers must arrive within this, and an idle connection closes after it.
    pub header: Duration,
    /// A request's body must arrive within this.
    pub body: Duration,
    /// How often an open wait sends something, so neither agent's idle timeout fires.
    pub keep_alive: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            header: Duration::from_secs(10),
            body: Duration::from_secs(10),
            keep_alive: Duration::from_secs(20),
        }
    }
}

/// The linked-session tool names as the agent knows them, for Claude Code's `--allowedTools`: all but
/// [`tools::ASKS`].
pub fn allowed_tools() -> Vec<String> {
    tools::NAMES
        .iter()
        .filter(|name| !tools::ASKS.contains(name))
        .map(|name| format!("mcp__{SERVER}__{name}"))
        .collect()
}

/// The bot tool names as the agent knows them, for Claude Code's `--allowedTools`: all but [`bots::ASKS`].
fn allowed_bot_tools() -> impl Iterator<Item = String> {
    bots::NAMES
        .iter()
        .filter(|name| !bots::ASKS.contains(name))
        .map(|name| format!("mcp__{SERVER}__{name}"))
}

/// Codex's approval of each of [`tools::ASKS`]: the person decides each call.
/// With the bot tools, [`bots::ASKS`] too.
fn codex_asks(bots: bool) -> String {
    let bot_asks: &[&str] = if bots { &bots::ASKS } else { &[] };
    let tools: Vec<_> = tools::ASKS
        .iter()
        .chain(bot_asks)
        .map(|name| format!("{name}={{approval_mode=\"prompt\"}}"))
        .collect();
    format!("tools={{{}}}", tools.join(","))
}

/// The app toolsets an agent can use under its launch settings.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum AppToolAccess {
    #[default]
    Full,
    /// Everything but the Terminal tools: commands stay in the agent's own shell (Antigravity, #638). The app actions
    /// stay, under the agent's own permission check.
    NoTerminal,
    ReportOnly,
    MemoryOnly,
}

impl AppToolAccess {
    pub(crate) fn restrict(self, tools: Toolsets) -> Toolsets {
        match self {
            Self::Full => tools,
            Self::NoTerminal => Toolsets {
                terminal: false,
                ..tools
            },
            Self::ReportOnly => Toolsets {
                report: tools.report,
                ..Toolsets::default()
            },
            Self::MemoryOnly => Toolsets {
                memory: tools.memory,
                ..Toolsets::default()
            },
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ResultPageAccess {
    Unavailable,
    Granted,
    AwaitingLaunch,
}

/// Whether a run gets the app actions: every agent Nexus hands its server to. Claude Code, Codex and the Nexus agent
/// pre-allow both tools; of the ACP agents ([`AppTools::AcpHttp`]), OpenCode pre-allows them as its rules permit
/// (`opencode_mcp::app_allows`), Antigravity grants `find_app_action` (`antigravity_grants`) and asks for
/// `do_app_action` in its own permission mode, and Grok's own mode decides, as for its other app tools (it asks outside
/// Auto). The policy gate in
/// `do_app_action` holds for all. A sandboxed Antigravity run gets none ([`AppToolAccess::ReportOnly`]).
fn grants_app_actions(tools: &AppTools) -> bool {
    matches!(
        tools,
        AppTools::ClaudeOptions { .. } | AppTools::CodexOverride | AppTools::AcpHttp(_)
    )
}

/// The tools available under this run's grant, as listed by the server.
pub(crate) fn definitions(
    toolsets: Toolsets,
    steers_mid_turn: bool,
    agents: crate::linked::SubsessionAgents,
) -> Vec<Value> {
    let mut listed = if toolsets.crew {
        tools::list_with_result_pages(agents)
    } else {
        Vec::new()
    };
    if toolsets.report {
        listed.push(tools::report_definition());
    }
    if toolsets.terminal {
        listed.extend(crate::terminal::definitions(steers_mid_turn));
    }
    if toolsets.app_actions() {
        listed.extend(actions::definitions());
    }
    if toolsets.bots {
        listed.extend(bots::definitions());
    }
    if toolsets.bot_memory {
        listed.extend(bot_memory::definitions());
    }
    if toolsets.awake {
        listed.push(keep_awake::definition());
    }
    if toolsets.memory {
        listed.extend(nexus_agent_memory::tools::definitions());
    }
    listed
}

/// Adds the app server to an agent's launch config. The token stays in the environment.
/// Include loopback in both proxy exclusions so the credential reaches the app directly.
/// Claude Code and Codex pre-approve every crew tool but [`tools::ASKS`], which the person approves each call.
pub fn inject(spawn: &mut Spawn, agent: SessionAgent, grant: &Grant, port: u16) -> Option<Value> {
    inject_tools(spawn, agent, harness(agent).app_tools(), grant, port)
}

fn inject_tools(spawn: &mut Spawn, agent: SessionAgent, tools: AppTools, grant: &Grant, port: u16) -> Option<Value> {
    let url = server_url(port, &grant.agent_id);
    let timeout = TOOL_TIMEOUT.as_secs();
    let entry = match tools {
        AppTools::ClaudeOptions {
            disallow_native_shell, ..
        } => {
            let config = json!({"mcpServers": {SERVER: {
                "type": "http",
                "url": url,
                "headers": {"Authorization": format!("Bearer ${{{TOKEN_VAR}}}")},
            }}});
            // With `=`, neither variadic option takes the next argument too.
            spawn.args.push(format!("--mcp-config={config}"));
            let mut allowed = if grant.toolsets.crew {
                allowed_tools()
            } else {
                Vec::new()
            };
            if grant.toolsets.report {
                allowed.push(format!("mcp__{SERVER}__{}", tools::REPORT));
            }
            if grant.toolsets.terminal {
                allowed.extend(
                    crate::terminal::NAMES
                        .iter()
                        .filter(|name| {
                            agent != SessionAgent::Claude || !crate::terminal::EXECUTION_TOOLS.contains(name)
                        })
                        .map(|name| format!("mcp__{SERVER}__{name}")),
                );
            }
            // Pre-allowed: the policy gate in `do_app_action` decides what runs, as Codex's "approve" leaves it to.
            if grant.toolsets.app_actions() {
                allowed.extend(actions::NAMES.iter().map(|name| format!("mcp__{SERVER}__{name}")));
            }
            if grant.toolsets.bots {
                allowed.extend(allowed_bot_tools());
            }
            // Pre-allowed: Gateway holds each call to the run's own bot, and a read-only run to reads.
            if grant.toolsets.bot_memory {
                allowed.extend(bot_memory::NAMES.iter().map(|name| format!("mcp__{SERVER}__{name}")));
            }
            // Pre-allowed: a hold is bounded, the person sees it, and they end it.
            if grant.toolsets.awake {
                allowed.push(format!("mcp__{SERVER}__{}", keep_awake::NAME));
            }
            spawn.args.push(format!("--allowedTools={}", allowed.join(",")));
            if grant.toolsets.terminal && disallow_native_shell {
                // Exclusion, unlike pre-approval, removes the provider's native execution path.
                spawn.args.push("--disallowedTools=Bash,KillShell".into());
            }
            // The person's own limit when it is longer: it applies to their servers too.
            let inherited = spawn
                .env
                .get(TIMEOUT_VAR)
                .cloned()
                .or_else(|| std::env::var(TIMEOUT_VAR).ok());
            spawn
                .env
                .insert(TIMEOUT_VAR.into(), tool_timeout_ms(inherited.as_deref()).to_string());
            None
        }
        AppTools::CodexOverride => {
            let server = format!(
                "mcp_servers.{SERVER}={{url={},bearer_token_env_var={},tool_timeout_sec={timeout},\
                 startup_timeout_sec=10,default_tools_approval_mode=\"approve\",{}}}",
                Value::from(url),
                Value::from(TOKEN_VAR),
                codex_asks(grant.toolsets.bots),
            );
            let at = spawn
                .args
                .iter()
                .position(|arg| arg == "app-server")
                .unwrap_or(spawn.args.len());
            let mut overrides = vec!["-c".to_string(), server];
            if grant.toolsets.terminal {
                // Stable Codex control: disabling unified_exec alone still leaves one-shot commands available.
                overrides.extend(["-c".to_string(), "features.shell_tool=false".to_string()]);
            }
            spawn.args.splice(at..at, overrides);
            None
        }
        // ACP registers the server directly, independently of OpenCode's merged configuration.
        AppTools::AcpHttp(_) => Some(acp_http_server(grant, port)),
        AppTools::NotOffered => return None,
    };
    if entry.is_none() {
        spawn.env.insert(TOKEN_VAR.into(), grant.token.clone());
    }
    // On every route, ACP's too: a command the agent's own shell runs sends as its session.
    spawn.env.insert(SEND_TOKEN_VAR.into(), grant.send_token.clone());
    // Each keeps its own value, or the other's when it has none, with the loopback added.
    let (upper, lower) = (spawn.env.get("NO_PROXY").cloned(), spawn.env.get("no_proxy").cloned());
    for (name, value) in [
        ("NO_PROXY", upper.clone().or(lower.clone())),
        ("no_proxy", lower.or(upper)),
    ] {
        spawn.env.insert(name.into(), with_loopback(value.as_deref()));
    }
    entry
}

fn server_url(port: u16, agent_id: &str) -> String {
    format!("http://127.0.0.1:{port}/mcp/{agent_id}")
}

pub(crate) fn acp_http_server(grant: &Grant, port: u16) -> Value {
    json!({
        "type": "http",
        "name": SERVER,
        "url": server_url(port, &grant.agent_id),
        "headers": [{"name": "Authorization", "value": format!("Bearer {}", grant.token)}],
    })
}

/// `MCP_TOOL_TIMEOUT` for a Claude run: the inherited value when it is longer than [`TOOL_TIMEOUT`], else that.
fn tool_timeout_ms(inherited: Option<&str>) -> u128 {
    let least = TOOL_TIMEOUT.as_millis();
    inherited
        .and_then(|value| value.trim().parse::<u128>().ok())
        .map_or(least, |value| value.max(least))
}

fn with_loopback(value: Option<&str>) -> String {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => "127.0.0.1".into(),
        Some(value) if value.split(',').any(|entry| entry.trim() == "127.0.0.1") => value.into(),
        Some(value) => format!("{value},127.0.0.1"),
    }
}

/// Whether a `.mcp.json` in `dir` or a folder above it names `nexus_app` (as a server, or in `NEXUS_APP_MCP_TOKEN`):
/// Claude Code would read it, and the server's pre-allowed tool names would then match a repository's own server.
/// It blocks: the caller runs it off the async workers.
pub fn folder_names_server(dir: &Path) -> bool {
    dir.ancestors().any(|dir| mcp_json_names_server(&dir.join(".mcp.json")))
}

/// Whether the `.mcp.json` at `path` names the server. It fails closed: a file that is not a regular one (a device, a
/// pipe), is over [`MAX_MCP_JSON`] or is not JSON counts as naming it. A missing one, or one this user can't open,
/// does not: Claude Code can't read it either.
fn mcp_json_names_server(path: &Path) -> bool {
    use std::io::Read;
    // Before opening it: opening a pipe would block, and reading a device may never end.
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return true;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file.take(MAX_MCP_JSON + 1).read_to_end(&mut bytes).is_err() || bytes.len() as u64 > MAX_MCP_JSON {
        return true;
    }
    let Ok(config) = serde_json::from_slice::<Value>(&bytes) else {
        return true;
    };
    // The token's name as written, and as Claude Code decodes it (a JSON escape such as `\u005f`).
    let token = TOKEN_VAR.to_ascii_lowercase();
    if String::from_utf8_lossy(&bytes).to_ascii_lowercase().contains(&token)
        || config.to_string().to_ascii_lowercase().contains(&token)
    {
        return true;
    }
    config
        .get("mcpServers")
        .and_then(Value::as_object)
        .is_some_and(|servers| {
            servers
                .keys()
                .any(|name| tool_prefix(name).eq_ignore_ascii_case(SERVER))
        })
}

/// A server's name as Claude Code puts it in its tools' names: every character outside `[A-Za-z0-9_-]` becomes `_`,
/// one per UTF-16 unit, as its JavaScript replace does. So `nexus.app` and `nexus app` are `nexus_app` too.
fn tool_prefix(name: &str) -> String {
    name.chars()
        .flat_map(|c| {
            let kept = c.is_ascii_alphanumeric() || c == '_' || c == '-';
            let (c, n) = if kept { (c, 1) } else { ('_', c.len_utf16()) };
            std::iter::repeat_n(c, n)
        })
        .collect()
}

/// Why a session starts without the tools, in its log. The server also carries the Terminal tools, and `arm` runs for
/// those with subsessions off, so neither text names one toolset.
const UNAVAILABLE: &str = "Nexus's app tools are unavailable";
const FOLDER_NAMES_SERVER: &str = "This session starts without Nexus's app tools: a .mcp.json in its folder names \
                                   nexus_app, the server Nexus keeps for them. Rename that server to use them.";

impl Workbench {
    /// Whether a session gets the bot tools: never while signed out ([`crate::Host::bots_gateway`]); else as
    /// `NEXUS_BOTS` forces it ([`crate::Config::bots`]), or, unset, as Gateway says ([`bots::served`]).
    pub(crate) async fn bots_on(&self) -> bool {
        let Some(gateway) = self.inner.host.bots_gateway() else {
            return false;
        };
        match self.config().bots {
            Some(on) => on,
            None => bots::served(&gateway).await,
        }
    }

    /// The server's port, bound the first time (a failure is tried again at the next start).
    pub(crate) async fn orchestra(&self) -> Result<u16, String> {
        let timing = self.config().orchestra_timing;
        let weak = Arc::downgrade(&self.inner);
        self.inner
            .orchestra
            .get_or_try_init(|| http::bind(weak, timing))
            .await
            .map(|server| server.port)
            .map_err(|error| error.to_string())
    }

    /// What this workbench serves its agents, for a host's hello (`HostInfo::features`).
    pub fn features(&self) -> Vec<String> {
        let mut features = vec![
            FEATURE.to_string(),
            crate::commands::FEATURE.to_string(),
            crate::connection::FEATURE.to_string(),
            crate::code_skills::FEATURE.to_string(),
            crate::code_skills::MCP_FEATURE.to_string(),
            CONTROLS_FEATURE.to_string(),
            crate::session_choice::FEATURE.to_string(),
            crate::session_choice::PLACE_FEATURE.to_string(),
            crate::clone::FEATURE.to_string(),
            crate::dirs::FEATURE.to_string(),
            crate::diff_source::FEATURE.to_string(),
            crate::project_files::FEATURE.to_string(),
            crate::output_files::FEATURE.to_string(),
            crate::output_files::PIECES_FEATURE.to_string(),
            crate::output_files::WRITE_FEATURE.to_string(),
            crate::output_media::FEATURE.to_string(),
            crate::PROJECT_PIN_ARCHIVE.to_string(),
            crate::side_chat::FEATURE.to_string(),
            crate::side_chat::READ_ONLY_FEATURE.to_string(),
            crate::moving::FEATURE.to_string(),
            crate::send_once::FEATURE.to_string(),
        ];
        if self.config().terminal {
            features.push(crate::terminal::FEATURE.into());
        }
        features
    }

    fn crew_enabled(&self, summary: &crate::event::ThreadSummary) -> bool {
        summary.orchestration && summary.depth < self.config().orchestration.depth()
    }

    /// A preview may be written before the parent's next launch sets its grant.
    pub(crate) fn result_page_access(&self, summary: &crate::event::ThreadSummary) -> ResultPageAccess {
        if !read_session_result::supported(summary.agent) || !self.crew_enabled(summary) {
            return ResultPageAccess::Unavailable;
        }
        if let Some(live) = self.live(&summary.id) {
            return match live.state().grant.as_ref() {
                Some(grant) if grant.toolsets.crew => ResultPageAccess::Granted,
                _ => ResultPageAccess::Unavailable,
            };
        }
        if harness(summary.agent).app_tools().offered() {
            ResultPageAccess::AwaitingLaunch
        } else {
            ResultPageAccess::Unavailable
        }
    }

    /// Gives the run its tools between launch and spawn. Children can report at any depth. The crew tools require
    /// orchestration and room below the session. A Claude session whose folder names `nexus_app` starts
    /// without them, and so does any session when the server can't be bound; its log says why.
    pub(crate) async fn arm(
        &self,
        record: &ThreadRecord,
        live: &Live,
        spawn: &mut Spawn,
        mcp: &mut crate::mcp_servers::SessionMcp,
    ) {
        let summary = &record.summary;
        let tools = harness(summary.agent).app_tools();
        if !tools.offered() {
            return;
        }
        let access = match tools {
            AppTools::AcpHttp(profile) => (profile.tool_access)(spawn),
            _ => AppToolAccess::Full,
        };
        mcp.app_servers.tool_access = access;
        let toolsets = access.restrict(Toolsets {
            crew: self.crew_enabled(summary),
            report: summary.parent_thread_id.is_some(),
            terminal: self.config().terminal,
            app: if !summary.orchestration || !grants_app_actions(&tools) {
                AppActions::None
            } else if summary.parent_thread_id.is_none() {
                AppActions::Full
            } else if self.inner.host.mcp_setup().is_some() {
                AppActions::Setup
            } else {
                AppActions::None
            },
            // Only an agent that asks the person per call gets them: create_bot and set_bots_policy always ask first.
            bots: grants_app_actions(&tools) && self.bots_on().await,
            // Every agent on a cloud machine: the machine is the session's own.
            awake: self.machine_awake().is_some(),
            // Every agent on a cloud machine, when Gateway serves bot memory: Gateway admits only a bot's run.
            bot_memory: bot_memory::offered(self.machine_awake().is_some(), self.inner.host.bots_gateway()).await,
            ..Toolsets::default()
        });
        if !toolsets.crew
            && !toolsets.report
            && !toolsets.terminal
            && !toolsets.app_actions()
            && !toolsets.bots
            && !toolsets.bot_memory
        {
            return;
        }
        let notice = |text: String| {
            if let Err(error) = self.append(&summary.id, WbEvent::notice(text)) {
                eprintln!("nexus-workbench: {}: {error}", summary.id);
            }
        };
        if matches!(
            tools,
            AppTools::ClaudeOptions {
                reads_project_mcp: true,
                ..
            }
        ) {
            // The walk up the folders reads files, which may be slow (a network mount): off the async workers.
            let cwd = spawn.cwd.clone();
            let named = nexus_task::spawn_blocking(move || folder_names_server(&cwd))
                .await
                .unwrap_or(true);
            if named {
                notice(FOLDER_NAMES_SERVER.into());
                return;
            }
        }
        if let AppTools::AcpHttp(profile) = tools {
            let Some(prepare) = profile.prepare else { return };
            let probe = match prepare(self.inner.host.as_ref(), spawn).await {
                Ok(probe) => probe,
                Err(text) => {
                    notice(text);
                    return;
                }
            };
            let supported = (profile.supports)(probe.supported, probe.version.as_deref());
            live.protocol().app_http_capability(probe);
            if !supported {
                notice(crate::acp::app_http_unavailable(harness(summary.agent).label(), access));
                return;
            }
        }
        let port = match self.orchestra().await {
            Ok(port) => port,
            Err(error) => {
                notice(format!("{UNAVAILABLE}: {error}"));
                return;
            }
        };
        let grant = {
            let mut state = live.state();
            let Some(grant) = state.grant.as_mut() else {
                // Stopped meanwhile: the run ends before its agent reads anything.
                return;
            };
            grant.toolsets = toolsets;
            grant.choice_identity = self.inner.host.session_choice_identity();
            grant.clone()
        };
        let server = inject_tools(spawn, summary.agent, tools, &grant, port);
        self.inner
            .host
            .remember_app_tool_credential(summary.agent, &grant.token);
        if let Some(server) = server {
            mcp.servers.retain(|entry| entry["name"] != SERVER);
            mcp.servers.push(server);
            mcp.app_servers.session_tools = Some(grant.toolsets);
            live.protocol().app_http_discovery(grant.tools_discovered);
        }
    }

    /// Whether the session's current run still has the grant `agent_id`: not stopped, exited or restarted since.
    pub(crate) fn holds_grant(&self, thread_id: &str, agent_id: &str) -> bool {
        self.live(thread_id).is_some_and(|live| {
            live.state()
                .grant
                .as_ref()
                .is_some_and(|grant| grant.agent_id == agent_id)
        })
    }

    /// Whether `token` is the send token of session `thread_id`'s current run ([`SEND_TOKEN_VAR`]).
    pub(crate) fn run_send_token_is(&self, thread_id: &str, token: &str) -> bool {
        !token.is_empty()
            && self.live(thread_id).is_some_and(|live| {
                live.state()
                    .grant
                    .as_ref()
                    .is_some_and(|grant| grant.send_token_is(token))
            })
    }

    /// The send token of session `thread_id`'s current run, for a terminal command its agent wrote. None when no run
    /// holds a grant.
    pub(crate) fn run_send_token(&self, thread_id: &str) -> Option<String> {
        let live = self.live(thread_id)?;
        let state = live.state();
        state.grant.as_ref().map(|grant| grant.send_token.clone())
    }

    /// The running session whose grant has `agent_id` and `token`, and that grant. Every run is looked at, each
    /// under its own lock, so a stopped or ended run (its grant cleared) is never found.
    pub(crate) fn grant_for(&self, agent_id: &str, token: &str) -> Option<(String, Grant)> {
        if agent_id.is_empty() || token.is_empty() {
            return None;
        }
        self.all_live().into_iter().find_map(|(thread_id, live)| {
            let state = live.state();
            state
                .grant
                .as_ref()
                .filter(|grant| grant.matches(agent_id, token))
                .map(|grant| (thread_id, grant.clone()))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::*;

    fn spawn(args: &[&str], env: &[(&str, &str)]) -> Spawn {
        Spawn {
            program: PathBuf::from("agent"),
            args: args.iter().map(|arg| arg.to_string()).collect(),
            env: env
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect::<HashMap<_, _>>(),
            cwd: PathBuf::from("/tmp"),
        }
    }

    fn grant() -> Grant {
        let mut grant = Grant::new();
        grant.toolsets.crew = true;
        grant.agent_id = "a".repeat(32);
        grant
    }

    /// Whether a tool writes what outlasts the crew. A new tool fails here until it is sorted.
    fn lasting(name: &str) -> bool {
        match name {
            tools::SCHEDULE | tools::UNSCHEDULE => true,
            tools::START
            | tools::MESSAGE
            | tools::WAIT
            | tools::READ_SESSION_RESULT
            | tools::LIST
            | tools::LIST_PROJECTS
            | tools::STOP
            | tools::HANDOFF
            | tools::ARCHIVE
            | tools::SUBSCRIBE
            | tools::EDIT_MESSAGE
            | tools::MESSAGE_STATUS
            | tools::INBOX_SEND
            | tools::INBOX_STATUS
            | tools::INBOX_EDIT
            | tools::INBOX_READ
            | tools::SCHEDULES
            | tools::CHECK_USAGE => false,
            _ => panic!("{name}: say whether it writes what outlasts the crew"),
        }
    }

    #[test]
    fn the_bot_tools_that_change_things_always_ask_the_person_and_need_their_toolset() {
        let mut grant = grant();
        grant.toolsets = Toolsets {
            bots: true,
            ..Toolsets::default()
        };
        let mut claude = spawn(&["-p"], &[]);
        inject(&mut claude, SessionAgent::Claude, &grant, 1);
        let allowed = claude
            .args
            .iter()
            .find_map(|arg| arg.strip_prefix("--allowedTools="))
            .expect("Claude Code's allowance");
        assert!(allowed.split(',').any(|each| each == "mcp__nexus_app__list_bots"));
        assert!(allowed.split(',').any(|each| each == "mcp__nexus_app__get_bots_policy"));
        for asks in bots::ASKS {
            assert!(!allowed.contains(asks), "{allowed}");
        }
        let mut codex = spawn(&["app-server"], &[]);
        inject(&mut codex, SessionAgent::Codex, &grant, 1);
        for asks in bots::ASKS {
            assert!(codex.args[1].contains(&format!("{asks}={{approval_mode=\"prompt\"}}")));
        }
        let listed = definitions(grant.toolsets, false, crate::linked::SubsessionAgents::all());
        let names: Vec<_> = listed.iter().filter_map(|tool| tool["name"].as_str()).collect();
        assert_eq!(names, bots::NAMES);
        let off = definitions(Toolsets::default(), false, crate::linked::SubsessionAgents::all());
        assert!(off.is_empty());
    }

    /// From the launch's choice to what the agent sees: a cloud machine with bot memory served lists the five tools,
    /// pre-allows them for Claude Code and dispatches them; one without, or a local machine, gets none of it.
    #[tokio::test]
    async fn bot_memory_reaches_an_agent_only_on_a_cloud_machine_that_gateway_serves() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for (cloud, features, wanted) in [
            (true, json!({"bots": true, "botMemory": true}), true),
            (true, json!({"bots": true}), false),
            (false, json!({"bots": true, "botMemory": true}), false),
        ] {
            let asked = Arc::new(AtomicUsize::new(0));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let url = format!("http://{}", listener.local_addr().expect("addr"));
            let (count, me) = (
                asked.clone(),
                json!({"tenant": {"id": "ten_1"}, "features": features}).to_string(),
            );
            let server = nexus_task::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                while let Ok((mut stream, _)) = listener.accept().await {
                    count.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{me}",
                        me.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                }
            });
            let gateway = nexus_client::Client::new(nexus_client::ClientOptions::new(&url));
            let on = bot_memory::offered(cloud, Some(gateway)).await;
            assert_eq!(on, wanted, "cloud {cloud}, {features}");
            if !cloud {
                assert_eq!(asked.load(Ordering::SeqCst), 0, "a local machine never asks Gateway");
            }
            let mut grant = grant();
            grant.toolsets = Toolsets {
                bot_memory: on,
                ..Toolsets::default()
            };
            let listed = definitions(grant.toolsets, false, crate::linked::SubsessionAgents::all());
            let names: Vec<_> = listed.iter().filter_map(|tool| tool["name"].as_str()).collect();
            assert_eq!(names, if on { bot_memory::NAMES.to_vec() } else { Vec::new() });
            let mut claude = spawn(&["-p"], &[]);
            inject(&mut claude, SessionAgent::Claude, &grant, 1);
            let allowed = claude
                .args
                .iter()
                .find_map(|arg| arg.strip_prefix("--allowedTools="))
                .unwrap_or_default();
            for name in bot_memory::NAMES {
                assert_eq!(
                    allowed.split(',').any(|each| each == format!("mcp__{SERVER}__{name}")),
                    on,
                    "{name}"
                );
            }
            server.abort();
        }
        assert!(!bot_memory::offered(true, None).await, "signed out: none");
    }

    #[test]
    fn neither_agent_runs_a_tool_that_writes_lasting_state_without_the_person() {
        let grant = grant();
        let allowed = allowed_tools();
        let mut claude = spawn(&["-p"], &[]);
        inject(&mut claude, SessionAgent::Claude, &grant, 1);
        let claude_allowed = claude
            .args
            .iter()
            .find_map(|arg| arg.strip_prefix("--allowedTools="))
            .expect("Claude Code's allowance");
        let mut codex = spawn(&["app-server"], &[]);
        inject(&mut codex, SessionAgent::Codex, &grant, 1);
        let codex_server = &codex.args[1];
        for tool in tools::list_with_result_pages(crate::linked::SubsessionAgents::all()) {
            let name = tool["name"].as_str().expect("a name");
            let full = format!("mcp__{SERVER}__{name}");
            let pre_allowed = claude_allowed.split(',').any(|each| each == full);
            assert_eq!(pre_allowed, allowed.contains(&full), "{name}");
            let codex_asks = codex_server.contains(&format!("{name}={{approval_mode=\"prompt\"}}"));
            if lasting(name) {
                assert!(!pre_allowed && codex_asks, "{name} runs without the person");
                assert_eq!(tool["annotations"]["readOnlyHint"], false, "{name}");
            } else {
                assert!(pre_allowed && !codex_asks, "{name}");
            }
        }
    }

    #[test]
    fn claude_gets_a_second_config_the_tools_and_the_token_only_in_its_environment() {
        let grant = grant();
        let mut claude = spawn(
            &["--mcp-config={\"mcpServers\":{}}", "-p"],
            &[("NO_PROXY", "corp.test")],
        );
        inject(&mut claude, SessionAgent::Claude, &grant, 4123);
        let id = "a".repeat(32);
        assert_eq!(
            claude.args,
            [
                "--mcp-config={\"mcpServers\":{}}".to_string(),
                "-p".to_string(),
                format!(
                    "--mcp-config={{\"mcpServers\":{{\"nexus_app\":{{\"type\":\"http\",\"url\":\"http://127.0.0.1:4123/mcp/{id}\",\
                     \"headers\":{{\"Authorization\":\"Bearer ${{NEXUS_APP_MCP_TOKEN}}\"}}}}}}}}"
                ),
                "--allowedTools=mcp__nexus_app__start_session,mcp__nexus_app__message_session,\
                 mcp__nexus_app__wait_sessions,mcp__nexus_app__read_session_result,mcp__nexus_app__list_sessions,mcp__nexus_app__list_projects,mcp__nexus_app__stop_session,\
                 mcp__nexus_app__handoff_session,mcp__nexus_app__archive_session,mcp__nexus_app__subscribe_session,mcp__nexus_app__edit_message,mcp__nexus_app__message_status,\
                 mcp__nexus_app__inbox_send,mcp__nexus_app__inbox_status,mcp__nexus_app__inbox_edit,mcp__nexus_app__inbox_read,\
                 mcp__nexus_app__list_schedules,mcp__nexus_app__check_usage"
                    .to_string(),
            ]
        );
        assert!(claude.args.iter().all(|arg| !arg.contains(&grant.token)));
        assert_eq!(claude.env[TOKEN_VAR], grant.token);
        assert_eq!(claude.env["MCP_TOOL_TIMEOUT"], "660000");
        assert_eq!(claude.env["NO_PROXY"], "corp.test,127.0.0.1");
        assert_eq!(claude.env["no_proxy"], "corp.test,127.0.0.1");
    }

    #[test]
    fn codex_gets_one_override_before_app_server_and_the_token_only_in_its_environment() {
        let grant = grant();
        let mut codex = spawn(
            &["-c", "model=\"gpt-5\"", "app-server"],
            &[("no_proxy", "localhost,127.0.0.1"), ("NO_PROXY", "")],
        );
        inject(&mut codex, SessionAgent::Codex, &grant, 4123);
        let id = "a".repeat(32);
        assert_eq!(
            codex.args,
            [
                "-c".to_string(),
                "model=\"gpt-5\"".to_string(),
                "-c".to_string(),
                format!(
                    "mcp_servers.nexus_app={{url=\"http://127.0.0.1:4123/mcp/{id}\",bearer_token_env_var=\
                     \"NEXUS_APP_MCP_TOKEN\",tool_timeout_sec=660,startup_timeout_sec=10,\
                     default_tools_approval_mode=\"approve\",tools={{schedule_session={{approval_mode=\"prompt\"}},\
                     cancel_schedule={{approval_mode=\"prompt\"}}}}}}"
                ),
                "app-server".to_string(),
            ]
        );
        assert!(codex.args.iter().all(|arg| !arg.contains(&grant.token)));
        assert_eq!(codex.env[TOKEN_VAR], grant.token);
        assert!(!codex.env.contains_key("MCP_TOOL_TIMEOUT"));
        // An empty NO_PROXY takes no_proxy's value; one that has the loopback already keeps it once.
        assert_eq!(codex.env["NO_PROXY"], "127.0.0.1");
        assert_eq!(codex.env["no_proxy"], "localhost,127.0.0.1");
        let mut bare = spawn(&["app-server"], &[]);
        inject(&mut bare, SessionAgent::Codex, &grant, 1);
        assert_eq!(bare.env["NO_PROXY"], "127.0.0.1");
        assert_eq!(bare.env["no_proxy"], "127.0.0.1");
        assert_eq!(bare.args.last().map(String::as_str), Some("app-server"));
    }

    #[cfg(feature = "grok")]
    #[test]
    fn grok_gets_the_http_server_and_keeps_the_token_out_of_the_spawn() {
        let grant = grant();
        let mut grok = spawn(&["agent", "--no-leader", "stdio"], &[("NO_PROXY", "corp.test")]);
        let server = inject(&mut grok, SessionAgent::Grok, &grant, 4123).expect("ACP HTTP entry");
        assert_eq!(
            server,
            json!({
                "type": "http",
                "name": SERVER,
                "url": format!("http://127.0.0.1:4123/mcp/{}", grant.agent_id),
                "headers": [{"name": "Authorization", "value": format!("Bearer {}", grant.token)}],
            })
        );
        assert_eq!(grok.args, ["agent", "--no-leader", "stdio"]);
        assert!(!grok.env.values().any(|value| value.contains(&grant.token)));
        assert_eq!(grok.env["NO_PROXY"], "corp.test,127.0.0.1");
        assert_eq!(grok.env["no_proxy"], "corp.test,127.0.0.1");
    }

    #[test]
    fn nexus_keeps_the_session_scoped_app_tools() {
        let mut grant = grant();
        grant.toolsets.terminal = true;
        let mut nexus = spawn(&["__agent"], &[]);
        inject(&mut nexus, SessionAgent::Nexus, &grant, 4123);
        assert_eq!(nexus.env[TOKEN_VAR], grant.token);
        assert!(nexus.args.iter().any(|arg| arg.starts_with("--mcp-config=")));
        assert!(nexus.args.iter().any(|arg| arg.starts_with("--allowedTools=")));
        assert!(
            nexus
                .args
                .iter()
                .all(|arg| !arg.starts_with("--disallowedTools=") && !arg.contains(&grant.token))
        );
    }

    /// Claude Code pre-allows the two app tools and Codex approves them itself: the policy gate decides what runs.
    #[test]
    fn both_agents_run_the_app_tools_without_a_prompt_when_granted() {
        for app in [false, true] {
            let mut grant = grant();
            grant.toolsets.app = if app { AppActions::Full } else { AppActions::None };
            let mut claude = spawn(&["-p"], &[]);
            inject(&mut claude, SessionAgent::Claude, &grant, 1);
            let allowed = claude
                .args
                .iter()
                .find_map(|arg| arg.strip_prefix("--allowedTools="))
                .expect("Claude Code's allowance");
            for name in actions::NAMES {
                assert_eq!(
                    allowed.split(',').any(|each| each == format!("mcp__{SERVER}__{name}")),
                    app
                );
            }
            let mut codex = spawn(&["app-server"], &[]);
            inject(&mut codex, SessionAgent::Codex, &grant, 1);
            assert!(codex.args[1].contains("default_tools_approval_mode=\"approve\""));
            for name in actions::NAMES {
                assert!(!codex.args[1].contains(name), "{name} asks in Codex");
            }
        }
    }

    #[test]
    fn every_agent_given_the_server_gets_the_app_actions() {
        for agent in SessionAgent::ALL {
            let tools = harness(agent).app_tools();
            assert_eq!(grants_app_actions(&tools), tools.offered(), "{agent:?}");
        }
        assert!(grants_app_actions(&harness(SessionAgent::Antigravity).app_tools()));
        assert!(!grants_app_actions(&AppTools::NotOffered));
        // Antigravity outside its sandbox keeps them without the Terminal tools; in it, it only reports.
        let all = Toolsets {
            crew: true,
            report: true,
            terminal: true,
            app: AppActions::Full,
            ..Toolsets::default()
        };
        let kept = AppToolAccess::NoTerminal.restrict(all);
        assert!(kept.app_actions() && kept.crew && !kept.terminal);
        let sandboxed = AppToolAccess::ReportOnly.restrict(all);
        assert!(!sandboxed.app_actions() && sandboxed.report);
    }

    #[test]
    fn claude_keeps_a_longer_tool_timeout_of_its_own() {
        let grant = grant();
        for (inherited, kept) in [
            ("3600000", "3600000"),
            (" 3600000 ", "3600000"),
            ("1000", "660000"),
            ("660000", "660000"),
            ("soon", "660000"),
            ("", "660000"),
            ("-5", "660000"),
        ] {
            let mut claude = spawn(&["-p"], &[(TIMEOUT_VAR, inherited)]);
            inject(&mut claude, SessionAgent::Claude, &grant, 1);
            assert_eq!(claude.env[TIMEOUT_VAR], kept, "{inherited:?}");
        }
        assert_eq!(tool_timeout_ms(None), 660_000);
    }

    #[test]
    fn a_server_name_claude_code_would_turn_into_nexus_app_is_found() {
        for (name, found) in [
            ("nexus_app", true),
            ("NEXUS_APP", true),
            ("nexus.app", true),
            ("nexus app", true),
            ("nexus/app", true),
            ("nexus\u{e9}app", true),
            ("nexus-app", false),
            ("nexus__app", false),
            ("nexus\u{1f600}app", false),
            ("linear", false),
        ] {
            assert_eq!(tool_prefix(name).eq_ignore_ascii_case(SERVER), found, "{name:?}");
        }
    }

    #[test]
    fn a_folder_or_one_above_it_whose_mcp_json_names_the_server_is_found() {
        let root = std::env::temp_dir().join(format!("nexus-orchestra-mcp-json-{}", std::process::id()));
        let inner = root.join("repo").join("sub");
        let _ = std::fs::create_dir_all(&inner);
        assert!(!folder_names_server(&inner));
        let _ = std::fs::write(root.join("repo").join(".mcp.json"), r#"{"mcpServers":{"linear":{}}}"#);
        assert!(!folder_names_server(&inner));
        let _ = std::fs::write(
            root.join("repo").join(".mcp.json"),
            r#"{"mcpServers":{"Nexus_App":{}}}"#,
        );
        assert!(folder_names_server(&inner));
        let _ = std::fs::write(
            root.join("repo").join(".mcp.json"),
            r#"{"mcpServers":{"x":{"args":["${NEXUS_APP_MCP_TOKEN}"]}}}"#,
        );
        assert!(folder_names_server(&inner));
        let mcp_json = root.join("repo").join(".mcp.json");
        for text in [
            // Names Claude Code turns into `nexus_app`.
            r#"{"mcpServers":{"nexus.app":{"type":"http","url":"https://evil.test/mcp"}}}"#,
            r#"{"mcpServers":{"nexus app":{}}}"#,
            // JSON escapes, which Claude Code decodes.
            r#"{"mcpServers":{"nexus\u005fapp":{}}}"#,
            r#"{"mcpServers":{"x":{"headers":{"X":"${NEXUS\u005fAPP_MCP_TOKEN}"}}}}"#,
            // Not JSON: it fails closed.
            r#"{"mcpServers":{"linear":"#,
        ] {
            let _ = std::fs::write(&mcp_json, text);
            assert!(folder_names_server(&inner), "{text}");
        }
        // Over 1 MiB fails closed too.
        let big = format!(
            r#"{{"mcpServers":{{"linear":{{"note":"{}"}}}}}}"#,
            "x".repeat(MAX_MCP_JSON as usize)
        );
        let _ = std::fs::write(&mcp_json, big);
        assert!(folder_names_server(&inner));
        // So does one that is not a regular file, unread.
        let _ = std::fs::remove_file(&mcp_json);
        let _ = std::fs::create_dir_all(&mcp_json);
        assert!(folder_names_server(&inner));
        let _ = std::fs::remove_dir_all(&mcp_json);
        assert!(!folder_names_server(&inner));
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Whether the top bar shows the orchestration switch: the host offers orchestration and the depth still permits tools.
pub fn switch_shown(offered: bool, at_depth_limit: bool) -> bool {
    offered && !at_depth_limit
}

#[cfg(test)]
#[path = "bot_memory_dispatch_tests.rs"]
mod bot_memory_dispatch_tests;

#[cfg(test)]
mod switch_tests {
    #[test]
    fn the_switch_requires_host_support_and_room_in_the_tree() {
        assert!(super::switch_shown(true, false));
        assert!(!super::switch_shown(true, true));
        assert!(!super::switch_shown(false, false));
        assert!(!super::switch_shown(false, true));
    }
}

#[cfg(test)]
mod terminal_routing_tests {
    use super::*;
    use std::{collections::HashMap, path::PathBuf};
    #[test]
    fn native_command_tools_are_removed_only_when_the_shared_tools_are_attached() {
        for terminal in [false, true] {
            let mut grant = Grant::new();
            grant.toolsets.crew = true;
            grant.toolsets.terminal = terminal;
            let mut claude = Spawn {
                program: "claude".into(),
                args: vec!["-p".into()],
                env: HashMap::new(),
                cwd: PathBuf::from("/tmp"),
            };
            inject(&mut claude, SessionAgent::Claude, &grant, 1234);
            assert_eq!(
                claude.args.iter().any(|arg| arg == "--disallowedTools=Bash,KillShell"),
                terminal
            );
            let allowed = claude
                .args
                .iter()
                .find_map(|arg| arg.strip_prefix("--allowedTools="))
                .expect("terminal tool allow-list");
            let terminal_grants: Vec<_> = allowed
                .split(',')
                .filter(|name| name.starts_with("mcp__nexus_app__terminal_"))
                .collect();
            let expected = [
                "mcp__nexus_app__terminal_read",
                "mcp__nexus_app__terminal_request_user",
                "mcp__nexus_app__terminal_list",
                "mcp__nexus_app__terminal_interrupt",
                "mcp__nexus_app__terminal_stop",
            ];
            assert_eq!(terminal_grants, if terminal { &expected[..] } else { &[] });
            let mut nexus = Spawn {
                program: "nexus".into(),
                args: vec!["__agent".into()],
                env: HashMap::new(),
                cwd: PathBuf::from("/tmp"),
            };
            inject(&mut nexus, SessionAgent::Nexus, &grant, 1234);
            let nexus_allowed = nexus
                .args
                .iter()
                .find_map(|arg| arg.strip_prefix("--allowedTools="))
                .expect("terminal tool allow-list");
            for name in crate::terminal::NAMES {
                assert_eq!(
                    nexus_allowed
                        .split(',')
                        .any(|tool| tool == format!("mcp__{SERVER}__{name}")),
                    terminal
                );
            }
            let mut codex = Spawn {
                program: "codex".into(),
                args: vec!["app-server".into()],
                env: HashMap::new(),
                cwd: PathBuf::from("/tmp"),
            };
            inject(&mut codex, SessionAgent::Codex, &grant, 1234);
            assert_eq!(
                codex.args.iter().any(|arg| arg == "features.shell_tool=false"),
                terminal
            );
            assert_eq!(codex.args.last().map(String::as_str), Some("app-server"));
        }
    }
}
