//! A session protocol for the Agent Client Protocol (JSON-RPC, one message per line).
//!
//! The driver initializes, then creates or loads a session. It waits for settings before sending the first prompt.
//! It streams updates, returns the person's approval choice, and queues prompts while a turn runs.
//! Agents read files and run commands in their process. The client offers no filesystem or terminal services.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::driver::{Out, Protocol, Say, Start, cap};
use crate::event::{Effort, Image, PermissionMode, PermissionSuggestion, Usage, WbEvent};
use crate::mcp_servers::SessionMcp;

mod interrupt;
mod levels;
mod permission;
mod profile;
mod steering;
mod wire;
use levels::{DefaultSource, HeldLevel, LevelPick, LevelState, ModelOutcome, field, option};
pub use profile::ProfileKind;
use steering::SteerOrigin;
pub use steering::Steering;

mod app_http;
pub use app_http::AppHttp;
pub(crate) use app_http::{
    AppDiscovery, advertises_http, app_http_unavailable, app_http_unchecked, requires_http_advertisement,
};

#[cfg(feature = "grok")]
mod plan_poll;

/// An HTTP capability result and the flag that invalidates it when this run disagrees.
#[derive(Clone)]
pub struct AppHttpProbe {
    pub supported: bool,
    pub version: Option<String>,
    pub stale: Arc<AtomicBool>,
}

const PROTOCOL_VERSION: u64 = 1;

/// The ACP capabilities Nexus sends when it initializes.
pub(crate) fn initialize_params() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false },
    })
}

/// Compatibility export for the original launch-argument helper.
pub use crate::harness::legacy_acp_args as args;

/// Protocol details supplied by an ACP harness. The driver takes ownership of its profile.
pub struct Profile {
    pub kind: ProfileKind,
    pub steering: Steering,
    pub name: Cow<'static, str>,
    pub sign_in: Option<Cow<'static, str>>,
    /// When set, refuse to open if the agent advertises any competing sign-in method.
    pub subscription_auth: Option<SubscriptionAuth>,
    pub sign_in_help: Cow<'static, str>,
    /// The provider id a Gateway launch locks the agent to (OpenCode's `nexus`). A sign-in error on a model under it is
    /// Gateway's refusal, not the agent's missing login, so the agent's own sign-in help would mislead.
    pub gateway_provider: Option<&'static str>,
    pub app_http: Option<&'static AppHttp>,
    pub modes: Option<ModeMapping>,
    pub auto: Option<AutoMode>,
    /// Whether mode evidence updates the workbench's launch settings.
    pub reports_auto_offered: bool,
    pub levels: Option<ThinkingLevels>,
    pub tool_presentation: Option<ToolPresentation>,
    /// Identifies the agent's MCP calls and unwraps their arguments.
    pub mcp_tool_name: Option<McpToolName>,
    /// Reads tool results the agent wraps in a vendor-specific envelope.
    pub mcp_tool_output: Option<McpToolOutput>,
    /// Reports a tool failure that requires stopping the turn.
    pub tool_session_failure: Option<ToolSessionFailure>,
    /// Delay title-only calls until the agent supplies their kind or arguments.
    pub wait_for_tool_kind: bool,
    /// A wrapper whose MCP name comes from its result. Its approval displays the wrapper and raw input.
    pub mcp_result_wrapper: Option<&'static str>,
    /// A quiet period ends a turn the agent started without a prompt request.
    pub own_turn_quiet: Duration,
}

/// The opening request whose metadata the harness supplies.
#[derive(Clone, Copy)]
pub enum SessionOpen {
    New,
    Load,
}

#[cfg(feature = "grok")]
type PlanUsageParser = fn(&Value, i64) -> Option<crate::plans::PlanUsage>;

/// Methods a personal subscription session may advertise at initialization.
pub struct SubscriptionAuth {
    pub required: &'static str,
    pub optional: &'static [&'static str],
}

impl SubscriptionAuth {
    pub(crate) fn accepts(&self, advertised: &Value) -> bool {
        let Some(methods) = advertised.as_array() else {
            return false;
        };
        methods
            .iter()
            .any(|method| method["id"].as_str() == Some(self.required))
            && methods.iter().all(|method| {
                method["id"]
                    .as_str()
                    .is_some_and(|id| id == self.required || self.optional.contains(&id))
            })
    }
}

#[derive(Clone, Copy)]
pub struct ModeMapping {
    pub native: fn(PermissionMode) -> Option<&'static str>,
    pub observed: fn(Option<&str>) -> Option<PermissionMode>,
    /// Require a known opening mode and a successful switch before releasing the first prompt.
    pub confirm_opening: bool,
    /// Some agents omit the opening mode. Require an explicit set_mode acknowledgement instead.
    pub accepts_unreported_opening: bool,
    /// Selects a native mode using any available Auto evidence.
    /// Returning the original mode after a refusal means there is no fallback.
    pub requested: fn(PermissionMode, Option<bool>) -> Option<&'static str>,
    /// Whether a change from the mode the agent started in to this one needs a new start, because the agent reads that
    /// part of a mode only as it starts (OpenCode's permission rules). Such a change is refused while the agent runs.
    pub at_start: fn(PermissionMode, PermissionMode) -> bool,
    /// Notice for an opening setting the agent cannot confirm.
    pub opening_notice: fn(PermissionMode) -> Option<&'static str>,
}

pub struct AutoMode {
    pub id: &'static str,
    pub unknown_mode_error: i64,
    /// Shown once a mode is set whose native id differs from the one asked for (a fallback), and for the modes
    /// `notice_for` names.
    pub policy_notice: Cow<'static, str>,
    /// Modes that also show `policy_notice` once set, given what the agent said of its Auto mode: a mode that never
    /// falls back, but whose unasked actions the account's policy still decides.
    pub notice_for: fn(PermissionMode, Option<bool>) -> bool,
}

type EditTexts<'a> = (Option<&'a str>, Option<&'a str>);

/// Vendor-specific tool payloads that need normalizing before they reach the session log.
pub struct ToolPresentation {
    pub edit_text: fn(Option<&Value>) -> EditTexts<'_>,
    pub output: fn(&Value) -> Option<Vec<String>>,
}

pub struct ThinkingLevels {
    pub option: &'static str,
    pub value: fn(Effort) -> Option<&'static str>,
    pub unsupported: Cow<'static, str>,
}

/// Resolves an ACP update using the names of the MCP servers Nexus launched for the session.
type McpToolName = for<'a> fn(&'a Value, &[String]) -> Option<McpTool<'a>>;
/// Extracts the MCP result text from the agent's protocol payload.
type McpToolOutput = for<'a> fn(&'a Value, &'a [Value]) -> Option<&'a str>;

type ToolSessionFailure = fn(&Value, &str, &Path) -> Option<String>;

pub(crate) fn tool_content_text(entry: &Value) -> Option<&str> {
    if entry["type"] == "content" {
        entry.pointer("/content/text")?.as_str()
    } else {
        None
    }
}

/// A tool's workbench name and the arguments passed to the MCP server.
pub struct McpTool<'a> {
    pub name: String,
    pub input: Option<Cow<'a, Value>>,
}

/// Whether a name segment can be used in a qualified MCP tool name.
pub(crate) fn mcp_name_segment(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("__")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// JSON-RPC's code for a method the client does not offer.
const NO_SUCH_METHOD: i64 = -32601;

/// JSON-RPC's code for a parameter the method does not accept (`Invalid params`).
const INVALID_PARAMS: i64 = -32602;

/// ACP's code for a request that needs the person signed in (`auth_required`).
pub(crate) const AUTH_REQUIRED: i64 = -32000;

/// What one of the client's requests was, for its answer.
#[derive(Debug, Clone, PartialEq)]
enum Asked {
    Initialize,
    Authenticate,
    /// `session/new` or `session/load`.
    Open,
    Prompt,
    Steer {
        origin: SteerOrigin,
        text: String,
    },
    /// A level request. None applies the opening setting and holds the first prompt.
    Level {
        request: Option<String>,
        model_revision: u64,
    },
    /// A mode request, with the native `acp_mode` and the sequence number for its answer.
    /// `request` is None for the opening mode.
    Mode {
        request: Option<String>,
        mode: PermissionMode,
        acp_mode: &'static str,
        sent: u64,
    },
    /// A model asked for, which counts once the agent takes it: the workbench's request, or none as the session opens.
    Model {
        request: Option<String>,
        model: String,
        config_update: Option<Value>,
    },
}

impl Asked {
    fn model(request: Option<String>, model: &str) -> Self {
        Self::Model {
            request,
            model: model.to_string(),
            config_update: None,
        }
    }
}

/// An approval the agent waits on.
struct Asking {
    /// The JSON-RPC id of the agent's request, as the agent sent it.
    rpc: Value,
    options: Vec<Value>,
    /// The tool call it asks to run.
    call: Option<String>,
}

/// A tool call as its updates describe it so far.
#[derive(Default)]
struct Call {
    kind: String,
    title: String,
    /// The agent's own name for the tool (`write_file`).
    name: String,
    /// The qualified MCP name in Tool and Approval events.
    /// Readers use it for logs, rows and folds, approval notices, linked results, context attribution, page cards
    /// and browser routing.
    mcp_name: Option<String>,
    result_wrapper: Option<&'static str>,
    /// The server's arguments without the agent's wrapper.
    mcp_input: Option<Value>,
    path: Option<String>,
    raw_input: Value,
    content: Vec<Value>,
    raw_output: Value,
    status: String,
    permission_snapshot: permission::ToolSnapshot,
    /// Its `Tool` event went out.
    shown: bool,
    /// Its `ToolResult` went out.
    ended: bool,
}

/// Memory instructions for a conversation opening with the host-provided MCP servers.
pub enum StartupInstructions {
    None,
    Memory(String),
    IgnoreEarlierMemory,
}

impl StartupInstructions {
    fn memory(&self) -> Option<&str> {
        match self {
            Self::Memory(text) => Some(text),
            Self::None | Self::IgnoreEarlierMemory => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptState {
    Idle,
    Running,
    Stopping,
}

pub struct Driver {
    profile: Profile,
    opening_commands: Option<(String, Vec<String>)>,
    cwd: String,
    native_id: String,
    resume: bool,
    /// Why this run cannot go on (a fork), said as it opens.
    refused: Option<String>,
    /// A message edit needs a cut the agent cannot make: the first prompt is refused.
    rewind_required: bool,
    /// A revert took the session back: the agent keeps the reverted turns, which is said once the conversation opens.
    reverted: bool,
    mode: PermissionMode,
    /// The mode the agent started in ([`ModeMapping::at_start`]).
    started_mode: PermissionMode,
    /// Whether the agent offers its `auto` mode: false once the session's answer lists modes without it, or the agent refused it.
    /// None while not known: a session's answer that lists no modes.
    auto_offered: Option<bool>,
    /// The `session/set_mode` requests sent so far. the agent answers out of order, but runs the mode of the last one it
    /// took, so an answer to an older one does not change the mode in force.
    modes_sent: u64,
    /// The session's mode the agent runs, as far as its answers say, with the mode request that set it: the mode it opened
    /// in (0), then the latest mode request it took.
    in_force: (u64, PermissionMode),
    /// The model the agent runs, as it said or took it.
    model: Option<String>,
    /// The model to ask for as the conversation opens.
    wanted_model: Option<String>,
    /// The values of the agent's `model` option, as the conversation opened ([`Driver::model_value`]).
    model_values: Vec<String>,
    required_launch_model: bool,
    effort: Option<Effort>,
    /// The agent's first model (the picker's Default row names it).
    default_model: Option<String>,
    levels: LevelState,
    /// The latest accepted model request. Older replies cannot replace its settings.
    last_model_reply: u64,
    version: Option<String>,
    /// The conversation, once the agent opened it.
    session: Option<String>,
    /// A load replays the conversation before its answer.
    loading: bool,
    /// The client asked the agent to sign in, after it said it needs a sign-in.
    signed_in: bool,
    /// Settings sent as the conversation opened that the agent has not answered: the first turn waits for them.
    settling: usize,
    first_prompt_sent: bool,
    accepts_images: bool,
    closed: bool,
    reported_opening_mode: Option<PermissionMode>,
    /// Thinking levels that wait for a model change the agent has not answered ([`Driver::set_level`]).
    held_levels: Vec<HeldLevel>,
    /// The agent's echo of the person's message under way, until its next update.
    echo: Option<String>,
    /// The last prompt while its read receipt is pending. The first action can serve as the receipt.
    prompted: Option<String>,
    steering: Steering,
    prompt_state: PromptState,
    /// The agent runs a turn it started itself, as it does when one of its background tasks ends. No `session/prompt`
    /// stands for it, so no answer ends it: a silence does ([`Protocol::quiet`]), or Stop.
    own_turn: bool,
    tool_failure: Option<String>,
    agent_temp_dir: PathBuf,
    /// Tool calls the agent started and has not ended.
    open_calls: HashSet<String>,
    next_rpc: u64,
    #[cfg(feature = "grok")]
    plan_poll: plan_poll::Poll,
    asked: HashMap<u64, Asked>,
    asking: HashMap<String, Asking>,
    calls: HashMap<String, Call>,
    /// The text block streaming now, and the thought, with their ids.
    text: Option<(String, String)>,
    thought: Option<(String, String)>,
    next_block: u64,
    /// A turn is under way, or waits for the conversation to open (`deferred`).
    running: bool,
    deferred: Option<(String, Vec<Image>)>,
    waiting: VecDeque<(String, Vec<Image>)>,
    started: Option<Instant>,
    context_window: Option<u64>,
    /// The MCP servers the host launched with ([`Protocol::session_mcp`]), sent as the conversation opens.
    mcp: SessionMcp,
    startup_instructions: StartupInstructions,
    app_http_capability: Option<AppHttpProbe>,
    app_http_discovery: Option<Arc<AtomicBool>>,
    early_app_discovery: Option<(String, AppDiscovery)>,
}

impl Driver {
    pub fn new(start: &Start, profile: Profile) -> Driver {
        let name = &profile.name;
        let refused = (start.resume && start.fork)
            .then(|| format!("{name} can't fork a conversation. Start a new {name} session instead."));
        let settings_managed_by_agent = profile.is_generic();
        let mode = if settings_managed_by_agent {
            PermissionMode::Default
        } else {
            start.mode
        };
        Driver {
            steering: profile.steering.before_initialize(),
            accepts_images: !profile.is_generic(),
            profile,
            opening_commands: None,
            cwd: start.cwd.to_string(),
            native_id: start.native_id.to_string(),
            resume: start.resume,
            refused,
            rewind_required: start.resume && start.rewind_required,
            reverted: start.resume && start.rewind.is_some() && !start.rewind_required,
            mode,
            started_mode: mode,
            auto_offered: None,
            modes_sent: 0,
            in_force: (0, PermissionMode::Default),
            model: None,
            wanted_model: start.model.filter(|_| !settings_managed_by_agent).map(String::from),
            model_values: Vec::new(),
            required_launch_model: false,
            effort: start.effort.filter(|_| !settings_managed_by_agent),
            default_model: None,
            levels: LevelState::default(),
            last_model_reply: 0,
            version: None,
            session: None,
            loading: false,
            signed_in: false,
            settling: 0,
            first_prompt_sent: false,
            closed: false,
            reported_opening_mode: None,
            held_levels: Vec::new(),
            echo: None,
            prompted: None,
            prompt_state: PromptState::Idle,
            own_turn: false,
            tool_failure: None,
            agent_temp_dir: crate::process::child_temp_dir(&HashMap::new(), Path::new(start.cwd)),
            open_calls: HashSet::new(),
            next_rpc: 0,
            #[cfg(feature = "grok")]
            plan_poll: plan_poll::Poll::default(),
            asked: HashMap::new(),
            asking: HashMap::new(),
            calls: HashMap::new(),
            text: None,
            thought: None,
            next_block: 0,
            running: false,
            deferred: None,
            waiting: VecDeque::new(),
            started: None,
            context_window: None,
            mcp: SessionMcp::default(),
            startup_instructions: StartupInstructions::None,
            app_http_capability: None,
            app_http_discovery: None,
            early_app_discovery: None,
        }
    }

    fn request(&mut self, asked: Asked, method: &str, params: Value) -> Out {
        self.next_rpc += 1;
        self.asked.insert(self.next_rpc, asked);
        Out::Reply(json!({ "jsonrpc": "2.0", "id": self.next_rpc, "method": method, "params": params }).to_string())
    }

    fn block(&mut self, kind: &str) -> String {
        self.next_block += 1;
        format!("acp-{kind}-{}", self.next_block)
    }

    fn answer(rpc: &Value, result: Value) -> Out {
        Out::Reply(json!({ "jsonrpc": "2.0", "id": rpc, "result": result }).to_string())
    }

    /// The run cannot go on: say why and close the agent's input.
    fn fail(text: String) -> Vec<Out> {
        vec![Out::Event(WbEvent::Error { text, detail: None }), Out::Close]
    }

    /// A load takes the servers again: an ACP agent starts a conversation's servers each time it opens it.
    fn open_session(&mut self) -> Out {
        let open = if self.resume {
            SessionOpen::Load
        } else {
            SessionOpen::New
        };
        let mut params = json!({ "cwd": self.cwd, "mcpServers": self.mcp.servers });
        if let ProfileKind::BuiltIn { meta, .. } = self.profile.kind {
            params["_meta"] = meta(
                self.started_mode,
                open,
                &self.mcp.app_servers,
                self.startup_instructions.memory(),
            );
        }
        match open {
            SessionOpen::Load => {
                self.loading = true;
                params["sessionId"] = json!(self.native_id);
                self.request(Asked::Open, "session/load", params)
            }
            SessionOpen::New => self.request(Asked::Open, "session/new", params),
        }
    }

    /// Report skipped servers when the conversation first opens.
    fn skipped_notices(&self) -> Vec<Out> {
        if self.resume {
            return Vec::new();
        }
        let remote = (!self.mcp.remote.is_empty()).then(|| {
            format!(
                "{} sessions in Nexus take only local MCP servers. Skipped: {}. \
                 To use one, add it in Settings as a Local command.",
                self.profile.name,
                self.mcp.remote.join(", ")
            )
        });
        let invalid_names = (!self.mcp.invalid_names.is_empty()).then(|| {
            let names: Vec<_> = self
                .mcp
                .invalid_names
                .iter()
                .map(|name| {
                    let reason = if name.is_ascii() {
                        "reserved name"
                    } else {
                        "non-ASCII name"
                    };
                    format!("{name} ({reason})")
                })
                .collect();
            format!(
                "Nexus skipped these MCP servers: {}. Rename them in Settings to use them.",
                names.join(", ")
            )
        });
        remote
            .into_iter()
            .chain(invalid_names)
            .chain(self.mcp.unavailable_notice())
            .map(|text| Out::Event(WbEvent::notice(text)))
            .collect()
    }

    /// The modes a session's answer offers: ACP's `modes.availableModes`, and the agent's `mode` config option. None when it
    /// lists neither.
    fn offered_modes(result: &Value) -> Option<Vec<String>> {
        let listed = |list: Option<&Value>, key: &str| -> Option<Vec<String>> {
            let list = list?.as_array()?;
            Some(
                list.iter()
                    .filter_map(|mode| mode.get(key).and_then(Value::as_str).map(String::from))
                    .collect(),
            )
        };
        let modes = listed(result.pointer("/modes/availableModes"), "id");
        let option = result
            .get("configOptions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|option| option.get("id").and_then(Value::as_str) == Some("mode"));
        let options = listed(option.and_then(|option| option.get("options")), "value");
        match (modes, options) {
            (None, None) => None,
            (modes, options) => Some(modes.into_iter().chain(options).flatten().collect()),
        }
    }

    /// A session's model as the agent's `model` option lists it. OpenCode on Gateway lists Gateway's models under its
    /// `nexus` provider (`nexus/zai/glm-5.3`), while the session keeps Gateway's id (`zai/glm-5.3`). Any other id, and
    /// any id before the conversation opens, stays as it is.
    fn model_value(&self, model: &str) -> String {
        let listed = |value: &str| self.model_values.iter().any(|listed| listed == value);
        let gateway = format!("nexus/{model}");
        if !listed(model) && listed(&gateway) {
            gateway
        } else {
            model.to_string()
        }
    }

    fn thought_level(&self, effort: Effort) -> Option<&'static str> {
        (self.profile.levels.as_ref()?.value)(effort)
    }

    fn unsupported_level(&self) -> &str {
        self.profile
            .levels
            .as_ref()
            .map_or("This agent takes no thinking level.", |levels| &levels.unsupported)
    }

    /// Sets `mode` in the agent: the workbench's change `request`, or None as the conversation opens.
    fn set_mode(&mut self, mode: PermissionMode, request: Option<String>) -> Option<Out> {
        let session = self.session.clone()?;
        let acp_mode = (self.profile.modes?.requested)(mode, self.auto_offered)?;
        let params = json!({ "sessionId": session, "modeId": acp_mode });
        self.modes_sent += 1;
        self.reported_opening_mode = None;
        let asked = Asked::Mode {
            request,
            mode,
            acp_mode,
            sent: self.modes_sent,
        };
        Some(self.request(asked, "session/set_mode", params))
    }

    fn set_option(&mut self, asked: Asked, option: &str, value: &str) -> Option<Out> {
        let session = self.session.clone()?;
        let params = json!({ "sessionId": session, "configId": option, "value": value });
        Some(self.request(asked, "session/set_config_option", params))
    }

    /// The conversation is open: report it, apply the session's settings, and send the turn that waited for it.
    fn opened(&mut self, result: &Value) -> Vec<Out> {
        self.loading = false;
        let reported = field(result, "sessionId").filter(|id| !id.is_empty());
        if self.profile.is_generic() {
            if self.resume && !result.is_object() {
                return self.refuse_resume("The agent returned an invalid load result.");
            }
            if self.resume && result.get("sessionId").is_some() && reported != Some(self.native_id.as_str()) {
                return self.refuse_resume("The agent returned a different or invalid session ID.");
            }
            if !self.resume && reported.is_none_or(|id| id.trim().is_empty()) {
                return self.fail_opening(format!("{} did not return a session ID.", self.profile.name));
            }
        }
        let session = reported.unwrap_or(&self.native_id).to_string();
        self.session = Some(session.clone());
        let current = |id| {
            option(result, id)
                .and_then(|option| field(option, "currentValue"))
                .map(String::from)
        };
        self.model = current("model");
        if self.profile.is_generic() {
            self.model = self
                .model
                .take()
                .or_else(|| field(&result["models"], "currentModelId").map(String::from));
        }
        let model_options = option(result, "model").and_then(|option| option.get("options"));
        self.model_values = model_options
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|choice| field(choice, "value").map(String::from))
            .collect();
        self.default_model = option(result, "model")
            .and_then(|option| option.pointer("/options/0/value"))
            .and_then(Value::as_str)
            .map(String::from);
        // A loaded conversation can already have a model selected.
        if !self.resume && model_options.is_none_or(|options| options.as_array().is_some_and(Vec::is_empty)) {
            self.default_model = self.model.clone();
        }
        let level_source = if self.resume {
            DefaultSource::Preserve
        } else {
            DefaultSource::Model
        };
        self.refresh_levels(result, level_source);
        self.auto_offered = self
            .profile
            .auto
            .as_ref()
            .and_then(|auto| Driver::offered_modes(result).map(|modes| modes.iter().any(|mode| mode == auto.id)));
        // A mode list can omit Auto. Confirm a listed mode only when the agent takes it.
        let offered = self
            .auto_offered
            .filter(|offered| !offered)
            .and_then(|offered| self.auto_evidence(offered));
        let opened_in = result
            .pointer("/modes/currentModeId")
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| current("mode"));
        let observed = self
            .profile
            .modes
            .and_then(|modes| (modes.observed)(opened_in.as_deref()));
        if let Some(modes) = self.profile.modes {
            if modes.confirm_opening {
                if (modes.requested)(self.mode, self.auto_offered).is_none() {
                    return self.refuse_opening_mode("This mode is unavailable.");
                }
                if observed.is_none() && !modes.accepts_unreported_opening {
                    return self.refuse_opening_mode("The agent did not report a supported mode.");
                }
            }
            self.in_force = (0, observed.unwrap_or(PermissionMode::Default));
        }
        let mut out = vec![Out::Init {
            native_id: session,
            model: self.model.clone(),
            version: self.version.clone(),
        }];
        if let Some((id, commands)) = self.opening_commands.take()
            && self.session.as_deref() == Some(&id)
        {
            out.push(Out::Event(WbEvent::Commands { commands }));
        }
        if self.profile.is_generic() && !self.resume {
            out.push(Out::Event(WbEvent::notice(format!(
                "{} manages its own permission mode.",
                self.profile.name
            ))));
        }
        out.extend(offered);
        out.extend(self.app_discovery_opened());
        out.extend(self.skipped_notices());
        let mut settings = Vec::new();
        if let Some(model) = self
            .wanted_model
            .take()
            .map(|model| self.model_value(&model))
            .filter(|model| self.model.as_ref() != Some(model))
        {
            let asked = Asked::model(None, &model);
            settings.extend(self.set_option(asked, "model", &model));
        }
        if let Some(modes) = self.profile.modes
            && ((modes.accepts_unreported_opening && observed.is_none())
                || (modes.confirm_opening && self.in_force.1 != self.mode)
                || (modes.requested)(self.mode, self.auto_offered) != (modes.native)(self.in_force.1))
        {
            settings.extend(self.set_mode(self.mode, None));
        }
        self.settling = settings.len();
        out.extend(settings);
        if self.reverted {
            out.push(Out::Event(WbEvent::Notice {
                kind: None,
                text: format!(
                    "{} keeps the reverted turns in its conversation, so it may still refer to them.",
                    self.profile.name
                ),
            }));
        }
        let pick = match self.effort {
            Some(effort) => match self.thought_level(effort) {
                Some(value) => Some(LevelPick::Explicit(value)),
                None => {
                    out.push(Out::Event(WbEvent::notice(format!(
                        "{} This session uses its default.",
                        self.unsupported_level()
                    ))));
                    None
                }
            },
            None => None,
        };
        if let Some(pick) = pick {
            self.settling += 1;
            out.extend(self.set_level(None, pick));
        }
        out.extend(self.send_deferred());
        out
    }

    fn refuse_opening_mode(&mut self, reason: &str) -> Vec<Out> {
        self.fail_opening(format!(
            "{} could not start in the requested mode: {reason}",
            self.profile.name
        ))
    }

    fn refuse_resume(&mut self, reason: &str) -> Vec<Out> {
        self.fail_opening(format!(
            "{} could not reopen this conversation. {reason} You can start a separate new session.",
            self.profile.name
        ))
    }

    fn fail_opening(&mut self, reason: String) -> Vec<Out> {
        self.closed = true;
        self.session = None;
        self.deferred = None;
        self.waiting.clear();
        Self::fail(reason)
    }

    fn confirming_opening_mode(&self) -> bool {
        !self.first_prompt_sent && self.profile.modes.is_some_and(|modes| modes.confirm_opening)
    }

    /// The turn that waited for the conversation and its settings, once both are there.
    fn send_deferred(&mut self) -> Vec<Out> {
        if self.session.is_none() || self.settling > 0 {
            return Vec::new();
        }
        if self.confirming_opening_mode()
            && (self.in_force.1 != self.mode || self.asked.values().any(|asked| matches!(asked, Asked::Mode { .. })))
        {
            return Vec::new();
        }
        let Some(mut prompt) = self.deferred.take() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        loop {
            let (text, images) = prompt;
            if images.is_empty() || self.accepts_images {
                out.extend(self.send_prompt(text, images));
                return out;
            }
            self.running = false;
            self.started = None;
            out.push(Out::Result {
                total_cost_usd: None,
                duration_ms: 0,
                error: Some(format!(
                    "{} does not support images. Remove the image and send the message again.",
                    self.profile.name
                )),
                interrupted: false,
                context_window: None,
            });
            let Some(next) = self.waiting.pop_front() else {
                return out;
            };
            self.running = true;
            self.started = Some(Instant::now());
            prompt = next;
        }
    }

    /// One setting sent as the conversation opened has its answer.
    fn settled(&mut self) -> Vec<Out> {
        self.settling = self.settling.saturating_sub(1);
        self.send_deferred()
    }

    fn prompt(&mut self, text: String, images: Vec<Image>) -> Vec<Out> {
        self.running = true;
        self.started = Some(Instant::now());
        self.deferred = Some((text, images));
        self.send_deferred()
    }

    /// The person's message as the agent took it: its echo, once whole (the agent may split it across updates). Without an echo,
    /// the message itself once the agent `acted` after it.
    fn taken(&mut self, acted: bool) -> Vec<Out> {
        let text = match self.echo.take() {
            Some(echo) => {
                self.prompted = None;
                Some(echo)
            }
            None if acted => self.prompted.take(),
            None => None,
        };
        let Some(text) = text else { return Vec::new() };
        vec![Out::Taken { texts: vec![text] }]
    }

    /// A visible update outside a prompt starts a turn.
    fn own_output(&mut self) {
        if !self.running && !self.own_turn {
            self.own_turn = true;
            self.started = Some(Instant::now());
        }
    }

    /// Whether the agent's own turn may end: nothing of it is still under way.
    fn own_turn_settled(&self) -> bool {
        self.own_turn && !self.running && self.asking.is_empty() && self.open_calls.is_empty()
    }

    /// The agent's own turn ends: its last text, then its result.
    fn end_own_turn(&mut self, interrupted: bool) -> Vec<Out> {
        self.own_turn = false;
        let error = self.tool_failure.take();
        let interrupted = interrupted && error.is_none();
        self.open_calls.clear();
        let mut out = self.end_text();
        out.push(Out::Result {
            total_cost_usd: None,
            duration_ms: self
                .started
                .take()
                .map_or(0, |started| started.elapsed().as_millis() as u64),
            error,
            interrupted,
            context_window: self.context_window,
        });
        if let Some((text, images)) = self.waiting.pop_front() {
            out.extend(self.prompt(text, images));
        }
        #[cfg(feature = "grok")]
        if self.profile.plan_usage().is_some() {
            self.plan_poll.turn_ended(tokio::time::Instant::now());
        }
        out
    }

    fn send_prompt(&mut self, text: String, images: Vec<Image>) -> Vec<Out> {
        if std::mem::take(&mut self.rewind_required) {
            self.running = false;
            self.waiting.clear();
            return vec![
                Out::Result {
                    total_cost_usd: None,
                    duration_ms: 0,
                    error: Some(format!(
                        "{} can't rewind a conversation. Send again to continue from the saved transcript.",
                        self.profile.name
                    )),
                    interrupted: false,
                    context_window: self.context_window,
                },
                Out::Close,
            ];
        }
        let Some(session) = self.session.clone() else {
            return Vec::new();
        };
        self.prompted = Some(text.clone());
        let mut params = Self::prompt_params(&session, &text, images);
        if !self.profile.is_generic()
            && !self.first_prompt_sent
            && matches!(self.startup_instructions, StartupInstructions::IgnoreEarlierMemory)
            && let Some(prompt) = params["prompt"].as_array_mut()
        {
            prompt.insert(prompt.len() - 1, json!({ "type": "text", "text": "Shared memory is unavailable for this launch. Ignore the earlier notes index." }));
        }
        self.first_prompt_sent = true;
        let request = self.request(Asked::Prompt, "session/prompt", params);
        self.prompt_state = PromptState::Running;
        vec![request]
    }

    fn prompt_params(session: &str, text: &str, images: Vec<Image>) -> Value {
        let mut prompt: Vec<Value> = images
            .into_iter()
            .map(|image| json!({ "type": "image", "mimeType": image.media_type, "data": image.data }))
            .collect();
        prompt.push(json!({ "type": "text", "text": text }));
        json!({ "sessionId": session, "prompt": prompt })
    }

    pub(crate) fn end_text(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if let Some((id, text)) = self.thought.take().filter(|(_, text)| !text.trim().is_empty()) {
            out.push(Out::Event(WbEvent::Thinking { id, text, parent: None }));
        }
        if let Some((id, text)) = self.text.take().filter(|(_, text)| !text.trim().is_empty()) {
            out.push(Out::Event(WbEvent::Text { id, text, parent: None }));
        }
        out
    }

    /// The turn ended: its tokens, its result, then the next message that waited for it.
    fn end_turn(&mut self, result: Option<&Value>, error: Option<String>) -> Vec<Out> {
        let stop = result
            .and_then(|result| result.get("stopReason"))
            .and_then(Value::as_str);
        let stopped = self.prompt_state == PromptState::Stopping || stop == Some("cancelled");
        // A turn that ran took its message. One refused or cancelled may not have: only an echo says so then.
        let mut out = self.taken(error.is_none() && !stopped);
        self.prompted = None;
        self.prompt_state = PromptState::Idle;
        // The prompt's answer ends the turn the agent may have run before it too: it streamed into this one.
        self.own_turn = false;
        let tool_failure = self.tool_failure.take();
        let interrupted = tool_failure.is_none() && stopped;
        out.extend(self.end_text());
        for id in self.open_calls.drain() {
            if let Some(call) = self.calls.get_mut(&id)
                && !call.shown
                && ((self.profile.wait_for_tool_kind && call.kind.is_empty()) || call.result_wrapper.is_some())
            {
                if call.result_wrapper.is_some() {
                    call.mcp_name = None;
                    call.mcp_input = None;
                }
                out.push(Self::show_tool(&self.profile, id, call));
            }
        }
        if self.profile.collects_usage()
            && let Some(usage) = result.and_then(|result| result.get("usage"))
        {
            let tokens = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            out.push(Out::Call {
                model: self.model.clone().unwrap_or_else(|| "unknown".into()),
                usage: Usage {
                    input_tokens: tokens("inputTokens"),
                    output_tokens: tokens("outputTokens"),
                    cache_read_tokens: tokens("cachedReadTokens"),
                    cache_write_tokens: tokens("cachedWriteTokens"),
                    // ACP reports no cache lifetime: these sessions show no warm-cache timer.
                    cache_writes: None,
                },
                parent: None,
            });
        }
        let error = tool_failure.or(error).or_else(|| match stop {
            Some("refusal") => Some(format!("{} refused to go on with this prompt.", self.profile.name)),
            Some("max_tokens") => Some(format!(
                "{} stopped: the reply reached its token limit.",
                self.profile.name
            )),
            Some("max_turn_requests") => Some(format!(
                "{} stopped: the turn reached its limit of model calls.",
                self.profile.name
            )),
            _ => None,
        });
        let generic = self.profile.is_generic();
        for (request_id, asking) in self.asking.drain() {
            if generic && !self.closed {
                out.push(Self::cancelled_approval(&asking.rpc));
            }
            out.push(Out::Cancelled { request_id });
        }
        if generic {
            // A peer can reuse a tool ID on its next prompt.
            self.calls.clear();
        }
        self.running = false;
        out.push(Out::Result {
            total_cost_usd: None,
            duration_ms: self
                .started
                .take()
                .map_or(0, |started| started.elapsed().as_millis() as u64),
            error,
            interrupted,
            context_window: self.context_window,
        });
        if let Some((text, images)) = self.waiting.pop_front() {
            out.extend(self.prompt(text, images));
        }
        #[cfg(feature = "grok")]
        if self.profile.plan_usage().is_some() {
            self.plan_poll.turn_ended(tokio::time::Instant::now());
        }
        out
    }

    /// An answer to one of the client's requests.
    fn auto_evidence(&self, offered: bool) -> Option<Out> {
        self.profile.reports_auto_offered.then_some(Out::AutoOffered(offered))
    }

    fn auto_mode(&self, id: &str) -> Option<&AutoMode> {
        self.profile.auto.as_ref().filter(|auto| auto.id == id)
    }

    #[cfg(feature = "grok")]
    fn billing_answer(&mut self, id: u64, message: &Value) -> Out {
        use crate::plans::grok::{BillingReply, auth_required, signed_out};
        let missing = message.pointer("/error/code").and_then(Value::as_i64) == Some(NO_SUCH_METHOD);
        let reply = if !self.plan_poll.answer(id, tokio::time::Instant::now(), missing) {
            None
        } else if missing {
            Some(BillingReply::Missing(self.version.clone()))
        } else if auth_required(message) {
            Some(BillingReply::Usage(signed_out(message)))
        } else {
            self.profile
                .plan_usage()
                .zip(message.get("result"))
                .filter(|_| message.get("error").is_none())
                .and_then(|(parse, result)| parse(result, crate::now_ms()))
                .map(BillingReply::Usage)
        };
        Out::PlanReply(reply)
    }

    fn answered(&mut self, id: u64, message: &Value) -> Vec<Out> {
        let Some(asked) = self.asked.remove(&id) else {
            return Vec::new();
        };
        let error = message.get("error").map(|error| {
            error
                .get("message")
                .and_then(Value::as_str)
                .map_or_else(|| error.to_string(), String::from)
        });
        let code = message.pointer("/error/code").and_then(Value::as_i64);
        let signed_out = code == Some(AUTH_REQUIRED);
        let result = message.get("result").cloned().unwrap_or(Value::Null);
        match (asked, error) {
            (Asked::Initialize, None) => {
                if self.profile.is_generic() {
                    if result["protocolVersion"].as_u64() != Some(PROTOCOL_VERSION) {
                        return self.reject_generic_run("The agent returned an unsupported ACP protocol version.");
                    }
                    self.accepts_images =
                        result.pointer("/agentCapabilities/promptCapabilities/image") == Some(&Value::Bool(true));
                }
                #[cfg(feature = "grok")]
                if self.profile.plan_usage().is_some() && crate::plans::grok::auth_required(message) {
                    let mut out = vec![Out::PlanReply(Some(crate::plans::grok::BillingReply::Usage(
                        crate::plans::grok::signed_out(message),
                    )))];
                    out.extend(Driver::fail(self.profile.sign_in_help.to_string()));
                    return out;
                }
                if let Some(auth) = &self.profile.subscription_auth
                    && !auth.accepts(&result["authMethods"])
                {
                    return Driver::fail(format!(
                        "{} could not verify subscription-only authentication. Check the Grok model and API key settings.",
                        self.profile.name
                    ));
                }
                if self.resume
                    && (self.profile.is_generic() || self.profile.subscription_auth.is_some())
                    && result.pointer("/agentCapabilities/loadSession") != Some(&Value::Bool(true))
                {
                    if self.profile.is_generic() {
                        return self.refuse_resume("The agent does not advertise session loading.");
                    }
                    return Driver::fail(format!("{} does not support loading this session.", self.profile.name));
                }
                self.version = result
                    .pointer("/agentInfo/version")
                    .and_then(Value::as_str)
                    .map(String::from);
                self.steering = self.profile.steering.initialized(&result);
                self.initialize_app_http(&result)
            }
            (Asked::Initialize, Some(error)) => {
                if self.profile.is_generic() {
                    return self.reject_generic_run(&error);
                }
                #[cfg(feature = "grok")]
                if self.profile.plan_usage().is_some() && crate::plans::grok::auth_required(message) {
                    let mut out = vec![Out::PlanReply(Some(crate::plans::grok::BillingReply::Usage(
                        crate::plans::grok::signed_out(message),
                    )))];
                    out.extend(Driver::fail(self.profile.sign_in_help.to_string()));
                    return out;
                }
                Driver::fail(format!("{} did not start its protocol: {error}", self.profile.name))
            }
            (Asked::Authenticate, None) => vec![self.open_session()],
            (Asked::Authenticate, Some(error)) => Driver::fail(self.sign_in(&error)),
            (Asked::Open, None) => self.opened(&result),
            (Asked::Open, Some(error)) if self.profile.is_generic() && self.resume => {
                let error = if signed_out { self.sign_in(&error) } else { error };
                self.refuse_resume(&error)
            }
            (Asked::Open, Some(error)) if self.profile.is_generic() => {
                let error = if signed_out {
                    self.sign_in(&error)
                } else {
                    format!("{} could not start this conversation: {error}", self.profile.name)
                };
                self.fail_opening(error)
            }
            // Retry an opening authentication request once, using the profile's method.
            (Asked::Open, Some(_)) if signed_out && self.profile.sign_in.is_some() && !self.signed_in => {
                self.loading = false;
                self.signed_in = true;
                let params = json!({ "methodId": self.profile.sign_in.as_deref() });
                vec![self.request(Asked::Authenticate, "authenticate", params)]
            }
            (Asked::Open, Some(error)) if signed_out => {
                let out = Driver::fail(self.sign_in(&error));
                #[cfg(feature = "grok")]
                if self.profile.plan_usage().is_some() {
                    return std::iter::once(Out::PlanReply(Some(crate::plans::grok::BillingReply::Usage(
                        crate::plans::grok::signed_out(message),
                    ))))
                    .chain(out)
                    .collect();
                }
                out
            }
            (Asked::Open, Some(error)) => {
                self.loading = false;
                let what = if self.resume { "reopen" } else { "start" };
                Driver::fail(format!(
                    "{} could not {what} this conversation: {error}",
                    self.profile.name
                ))
            }
            (Asked::Prompt, None)
                if self.profile.is_generic()
                    && !matches!(
                        field(&result, "stopReason"),
                        Some("end_turn" | "max_tokens" | "max_turn_requests" | "refusal" | "cancelled")
                    ) =>
            {
                self.reject_generic_run("The agent returned an invalid prompt result.")
            }
            (Asked::Prompt, error) => {
                let error = error.map(|error| if signed_out { self.sign_in(&error) } else { error });
                self.end_turn(Some(&result), error)
            }
            (Asked::Steer { origin, text }, error) => self.extension_answered(origin, text, &result, error),
            (
                Asked::Level {
                    request,
                    model_revision,
                },
                error,
            ) => {
                let result = match error {
                    None => {
                        self.level_taken(model_revision, &result);
                        Ok(())
                    }
                    Some(error) => {
                        // Other failures, such as authentication, keep the agent's own message.
                        let invalid = code == Some(INVALID_PARAMS);
                        let error = if invalid {
                            self.unsupported_level().to_string()
                        } else {
                            error
                        };
                        Err(if request.is_none() {
                            let suffix = if invalid { " This session uses its default." } else { "" };
                            format!(
                                "{} did not take this session's thinking level: {error}{suffix}",
                                self.profile.name
                            )
                        } else {
                            error
                        })
                    }
                };
                self.level_answered(request, result)
            }
            (
                Asked::Model {
                    request,
                    model,
                    config_update,
                },
                error,
            ) => {
                let outcome = if error.is_none() {
                    self.model_taken(id, model, &result, config_update);
                    ModelOutcome::Taken
                } else {
                    ModelOutcome::Refused
                };
                let mut out = match (request, error) {
                    (Some(request_id), error) => vec![Out::Ack { request_id, error }],
                    (None, None) => self.settled(),
                    (None, Some(_)) if self.required_launch_model => {
                        self.session = None;
                        self.deferred = None;
                        self.waiting.clear();
                        self.held_levels.clear();
                        return Driver::fail(format!(
                            "{} could not select this session's saved server model.",
                            self.profile.name
                        ));
                    }
                    (None, Some(error)) => {
                        let mut out = vec![Out::Event(WbEvent::notice(format!(
                            "{} did not take this session's model: {error}",
                            self.profile.name
                        )))];
                        out.extend(self.settled());
                        out
                    }
                };
                out.extend(self.release_levels(id, outcome));
                out
            }
            (
                Asked::Mode {
                    request,
                    mode,
                    acp_mode,
                    sent,
                },
                error,
            ) => {
                let opening = request.is_none();
                if self.confirming_opening_mode() && sent == self.modes_sent {
                    if let Some(error) = error.as_deref() {
                        return self.refuse_opening_mode(error);
                    }
                    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || !result.is_object() {
                        return self.refuse_opening_mode("The agent did not confirm the mode.");
                    }
                    if let Some(reported) = result
                        .get("currentModeId")
                        .or_else(|| result.pointer("/modes/currentModeId"))
                        && reported.as_str() != Some(acp_mode)
                    {
                        return self.refuse_opening_mode("The agent confirmed a different mode.");
                    }
                    if let Some(reported) = self.reported_opening_mode
                        && reported != mode
                        && self.profile.modes.and_then(|modes| (modes.native)(reported)) != Some(acp_mode)
                    {
                        return self.refuse_opening_mode("The agent reported a different mode.");
                    }
                }
                let mut out = Vec::new();
                match (request, error) {
                    (request, None) => {
                        if self.auto_mode(acp_mode).is_some() {
                            out.extend(self.auto_evidence(true));
                        }
                        let latest = sent > self.in_force.0;
                        if latest {
                            self.in_force = (sent, mode);
                        }
                        let policy_notice = self.profile.auto.as_ref().filter(|auto| {
                            latest
                                && (self
                                    .profile
                                    .modes
                                    .is_some_and(|modes| Some(acp_mode) != (modes.native)(mode))
                                    || (auto.notice_for)(mode, self.auto_offered))
                        });
                        if let Some(request_id) = request {
                            out.push(Out::Ack {
                                request_id,
                                error: None,
                            });
                        }
                        if let Some(auto) = policy_notice
                            && (!opening || !self.resume)
                        {
                            out.push(Out::Event(WbEvent::notice(auto.policy_notice.to_string())));
                        }
                        if opening
                            && latest
                            && !self.resume
                            && let Some(text) = self.profile.modes.and_then(|modes| (modes.opening_notice)(mode))
                        {
                            out.push(Out::Event(WbEvent::notice(text)));
                        }
                    }
                    // Retry an unknown Auto mode with the profile's fallback if this is still the latest request.
                    (request, Some(_))
                        if self
                            .auto_mode(acp_mode)
                            .is_some_and(|auto| code == Some(auto.unknown_mode_error))
                            && self.profile.modes.is_some_and(|modes| {
                                (modes.requested)(mode, Some(false)).is_some_and(|fallback| fallback != acp_mode)
                            }) =>
                    {
                        self.auto_offered = Some(false);
                        out.extend(self.auto_evidence(false));
                        if sent == self.modes_sent
                            && let Some(again) = self.set_mode(mode, request.clone())
                        {
                            out.push(again);
                            return out;
                        }
                        if let Some(request_id) = request {
                            out.push(Out::Ack {
                                request_id,
                                error: None,
                            });
                        }
                    }
                    (Some(request_id), error) => out.push(Out::Ack { request_id, error }),
                    (None, Some(error)) => out.push(Out::Event(WbEvent::Notice {
                        kind: None,
                        text: format!(
                            "{} did not take this session's permission mode: {error}",
                            self.profile.name
                        ),
                    })),
                }
                if opening {
                    out.extend(self.settled());
                } else if self.confirming_opening_mode() {
                    out.extend(self.send_deferred());
                }
                out
            }
        }
    }

    fn sign_in(&self, error: &str) -> String {
        let Profile {
            name,
            sign_in_help,
            gateway_provider,
            ..
        } = &self.profile;
        let model = self.model.as_deref().or(self.wanted_model.as_deref());
        if let Some((provider, model)) = gateway_provider.zip(model)
            && let Some(model) = model.strip_prefix(provider).and_then(|rest| rest.strip_prefix('/'))
        {
            return format!(
                "Nexus refused {name}'s call to {model} ({error}). Your organization may have no key for this model's \
                 provider. Pick another model, or ask an admin to add the key."
            );
        }
        format!("{name} is not signed in ({error}). {sign_in_help}, then send again.")
    }

    /// MCP calls can have kind `execute`. Use their qualified name and arguments before checking the kind.
    fn shown_as(call: &Call, profile: &Profile) -> (String, Value) {
        if let Some(name) = &call.mcp_name {
            let input = call.mcp_input.as_ref().unwrap_or(&call.raw_input);
            return (name.clone(), input.clone());
        }
        if call.kind == "execute" {
            let command = ["command", "Command", "CommandLine"]
                .iter()
                .find_map(|key| call.raw_input.get(*key).and_then(Value::as_str))
                .unwrap_or(&call.title);
            return ("Bash".into(), json!({ "command": command }));
        }
        let diff = call
            .content
            .iter()
            .find(|entry| entry.get("type").and_then(Value::as_str) == Some("diff"));
        let path = diff
            .and_then(|diff| diff.get("path"))
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| call.path.clone())
            .unwrap_or_default();
        match call.kind.as_str() {
            "read" => ("Read".into(), json!({ "file_path": path })),
            "edit" => {
                let (old, new) = match &profile.tool_presentation {
                    Some(presentation) => (presentation.edit_text)(diff),
                    None => (
                        diff.and_then(|diff| diff["oldText"].as_str()),
                        diff.and_then(|diff| diff["newText"].as_str()),
                    ),
                };
                match old {
                    Some(old) => (
                        "Edit".into(),
                        json!({ "file_path": path, "old_string": old, "new_string": new.unwrap_or("") }),
                    ),
                    None => (
                        "Write".into(),
                        json!({ "file_path": path, "content": new.unwrap_or("") }),
                    ),
                }
            }
            _ => {
                let name = [&call.name, &call.title]
                    .into_iter()
                    .find(|name| !name.is_empty())
                    .cloned()
                    .unwrap_or_else(|| profile.name.to_string());
                (name, call.raw_input.clone())
            }
        }
    }

    fn show_tool(profile: &Profile, id: String, call: &mut Call) -> Out {
        call.shown = true;
        let (name, input) = Self::shown_as(call, profile);
        Out::Event(WbEvent::Tool {
            id,
            name,
            input,
            parent: None,
        })
    }

    /// Takes in one tool call update; shows the call once enough is known, and its result once it ends.
    fn tool(&mut self, update: &Value, asked: bool) -> Vec<Out> {
        let generic = self.profile.is_generic();
        let Some(id) = field(update, "toolCallId").filter(|id| !generic || !id.trim().is_empty()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let terminal_update = if generic && !asked {
            match self.apply_tool_update(id, update) {
                permission::ToolUpdate::Accepted => None,
                permission::ToolUpdate::CancelApproval => {
                    out = self.cancel_tool_approvals(id);
                    None
                }
                permission::ToolUpdate::Refused => {
                    out = self.cancel_tool_approvals(id);
                    let Some(status @ ("completed" | "failed")) = field(update, "status") else {
                        return out;
                    };
                    Some(json!({ "status": status }))
                }
            }
        } else {
            None
        };
        let update = terminal_update.as_ref().unwrap_or(update);
        let id = id.to_string();
        out.extend(self.end_text());
        let text = |key: &str| update.get(key).and_then(Value::as_str).map(String::from);
        let mcp_tool = self
            .profile
            .mcp_tool_name
            .and_then(|normalize| normalize(update, &self.mcp.names()));
        let call = self.calls.entry(id.clone()).or_default();
        let native_shell = self.profile.app_http.is_some_and(|app| {
            update["title"]
                .as_str()
                .is_some_and(|name| name == app.shell || app.shell_aliases.contains(&name))
        });
        if let Some(kind) = text("kind") {
            call.kind = kind;
        } else if native_shell {
            call.kind = "execute".into();
        }
        if let Some(title) = text("title") {
            call.title = title;
        }
        if let Some(name) = text("name") {
            call.name = name;
        }
        if call.kind == "execute" {
            call.result_wrapper = None;
        } else if let Some(wrapper) = self.profile.mcp_result_wrapper
            && (call.name == wrapper || call.title == wrapper)
        {
            call.result_wrapper = Some(wrapper);
        }
        if self.profile.mcp_result_wrapper.is_some() {
            if update.get("rawOutput").is_some() && !asked {
                call.mcp_name = mcp_tool.as_ref().map(|tool| tool.name.clone());
                call.mcp_input = mcp_tool.and_then(|tool| tool.input.map(Cow::into_owned));
            }
        } else if let Some(tool) = mcp_tool {
            if call.mcp_name.as_deref() != Some(&tool.name) {
                call.mcp_input = None;
            }
            call.mcp_name = Some(tool.name);
            if let Some(input) = tool.input {
                call.mcp_input = Some(input.into_owned());
            }
        }
        if (!generic || !call.ended)
            && let Some(status) = text("status")
        {
            call.status = status;
        }
        if let Some(path) = update.pointer("/locations/0/path").and_then(Value::as_str) {
            call.path = Some(path.to_string());
        }
        if let Some(input) = update.get("rawInput") {
            call.raw_input = input.clone();
        }
        if let Some(output) = update.get("rawOutput") {
            call.raw_output = output.clone();
        }
        // The first diff is what the person approved; the agent's last one can differ in its trailing line breaks.
        let ended = matches!(call.status.as_str(), "completed" | "failed");
        let take_content = if !generic && call.kind == "edit" {
            call.content.is_empty()
        } else {
            self.profile.tool_presentation.is_none() || (ended && !asked)
        };
        if let Some(content) = update.get("content").and_then(Value::as_array)
            && take_content
        {
            call.content = content.clone();
        }
        if ended {
            self.open_calls.remove(&id);
        } else {
            self.open_calls.insert(id.clone());
        }
        let call = self.calls.entry(id.clone()).or_default();
        let waits_for_kind = self.profile.wait_for_tool_kind
            && call.kind.is_empty()
            && call.name.is_empty()
            && call.mcp_name.is_none()
            && call.raw_input.is_null();
        let waits_for_diff = call.mcp_name.is_none()
            && matches!(call.kind.as_str(), "edit" | "delete" | "move")
            && call.content.is_empty();
        let waits_for_result = call.result_wrapper.is_some();
        if !call.shown && (ended || (!waits_for_result && (asked || !(waits_for_kind || waits_for_diff)))) {
            out.push(Self::show_tool(&self.profile, id.clone(), call));
        }
        if ended && !call.ended {
            call.ended = true;
            let mcp_output = self
                .profile
                .mcp_tool_output
                .and_then(|format| format(&call.raw_output, &call.content));
            let mut output: Vec<String> = call
                .content
                .iter()
                .filter_map(tool_content_text)
                .map(String::from)
                .collect();
            if mcp_output.is_none() && output.is_empty() {
                if let Some(formatted) = self
                    .profile
                    .tool_presentation
                    .as_ref()
                    .and_then(|presentation| (presentation.output)(&call.raw_output))
                {
                    output = formatted;
                } else {
                    match &call.raw_output {
                        Value::String(text) => output.push(text.clone()),
                        Value::Null => {}
                        Value::Object(map) if map.is_empty() => {}
                        other => output.push(other.to_string()),
                    }
                }
            }
            let (output, truncated) = cap(mcp_output.map_or_else(|| output.join("\n"), String::from));
            let is_error = call.status == "failed";
            let failure = if is_error
                && !asked
                && self.tool_failure.is_none()
                && let Some(session_id) = self.session.as_deref()
                && let Some(failure) = self.profile.tool_session_failure
            {
                failure(&call.raw_output, session_id, &self.agent_temp_dir)
            } else {
                None
            };
            out.push(Out::Event(WbEvent::ToolResult {
                id,
                output,
                images: Vec::new(),
                is_error,
                truncated,
                parent: None,
            }));
            if let Some(text) = failure {
                self.cancel_for_tool_failure(text, &mut out);
            }
        }
        out
    }

    fn advertised_commands(&mut self, params: &Value, update: &Value) -> Vec<Out> {
        let Some((id, commands)) = field(params, "sessionId").zip(crate::code_skills::acp_commands(update)) else {
            return Vec::new();
        };
        if self.matches_session(params) {
            return vec![Out::Event(WbEvent::Commands { commands })];
        }
        // Some peers send the update before answering session/new. Publish it only if that answer names this session.
        if self.session.is_none() && self.asked.values().any(|ask| matches!(ask, Asked::Open)) {
            self.opening_commands = Some((id.into(), commands));
        }
        Vec::new()
    }

    fn matches_session(&self, params: &Value) -> bool {
        self.session
            .as_deref()
            .is_some_and(|session| field(params, "sessionId") == Some(session))
    }

    /// The agent asks before a tool runs.
    fn approve(&mut self, rpc: Value, params: &Value, valid_envelope: bool) -> Vec<Out> {
        let call = &params["toolCall"];
        let generic = self.profile.is_generic();
        let options = params["options"].as_array().map_or(&[][..], Vec::as_slice);
        let tool_use_id = if generic {
            match self.generic_permission(&rpc, params, options, valid_envelope) {
                Ok(id) => Some(id),
                Err(out) => return out,
            }
        } else {
            let id = field(call, "toolCallId");
            if self.tool_failure.is_some() {
                if let Some(id) = id {
                    self.open_calls.remove(id);
                }
                return vec![Self::cancelled_approval(&rpc)];
            }
            id
        };
        self.own_output();
        let mut out = self.taken(true);
        out.extend(self.tool(call, true));
        let tool_use_id = tool_use_id.map(String::from);
        let (tool, input) = tool_use_id
            .as_ref()
            .and_then(|id| self.calls.get(id))
            .map(|call| {
                if generic {
                    return ("ACP tool".into(), call.permission_snapshot.approval_input());
                }
                match call.result_wrapper {
                    Some(wrapper) => (wrapper.into(), call.raw_input.clone()),
                    None => Self::shown_as(call, &self.profile),
                }
            })
            .unwrap_or_else(|| (self.profile.name.to_string(), Value::Null));
        let suggestions = options
            .iter()
            .filter(|option| !generic && field(option, "kind") == Some(permission::ALLOW_ALWAYS))
            .map(|option| PermissionSuggestion {
                kind: permission::ALLOW_ALWAYS.into(),
                label: option
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Always allow")
                    .to_string(),
                raw: option.get("optionId").cloned().unwrap_or(Value::Null),
            })
            .collect();
        let request_id = self.block("approval");
        self.asking.insert(
            request_id.clone(),
            Asking {
                rpc,
                options: options.to_vec(),
                call: tool_use_id.clone(),
            },
        );
        out.push(Out::Event(WbEvent::Approval {
            request_id,
            tool_use_id,
            tool,
            input,
            description: call.get("title").and_then(Value::as_str).map(String::from),
            suggestions,
            parent: None,
        }));
        out
    }

    fn update(&mut self, update: &Value) -> Vec<Out> {
        let text = |key: &str| update.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let chunk = || {
            update
                .pointer("/content/text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let kind = text("sessionUpdate");
        if kind == "current_mode_update"
            && self.confirming_opening_mode()
            && let Some(modes) = self.profile.modes
        {
            let Some(reported) = (modes.observed)(update.get("currentModeId").and_then(Value::as_str)) else {
                return self.refuse_opening_mode("The agent reported an unsupported mode.");
            };
            if !self.asked.values().any(|asked| matches!(asked, Asked::Mode { .. }))
                && reported != self.mode
                && (modes.native)(reported) != (modes.requested)(self.mode, self.auto_offered)
            {
                return self.refuse_opening_mode("The agent changed to a different mode.");
            }
            self.reported_opening_mode = Some(reported);
        }
        if kind == "user_message_chunk" {
            if self.running {
                self.echo.get_or_insert_default().push_str(&chunk());
            }
            return Vec::new();
        }
        let acted = matches!(
            kind.as_str(),
            "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update" | "plan"
        );
        let mut out = self.taken(acted);
        out.extend(match kind.as_str() {
            "agent_message_chunk" => {
                let mut out = Vec::new();
                if let Some((id, thought)) = self.thought.take().filter(|(_, text)| !text.trim().is_empty()) {
                    out.push(Out::Event(WbEvent::Thinking {
                        id,
                        text: thought,
                        parent: None,
                    }));
                }
                if self.text.is_none() {
                    let id = self.block("text");
                    self.text = Some((id, String::new()));
                }
                if let Some((id, so_far)) = &mut self.text {
                    so_far.push_str(&chunk());
                    out.push(Out::Delta {
                        id: id.clone(),
                        text: so_far.clone(),
                        parent: None,
                    });
                }
                out
            }
            "agent_thought_chunk" => {
                let mut out = Vec::new();
                if let Some((id, text)) = self.text.take().filter(|(_, text)| !text.trim().is_empty()) {
                    out.push(Out::Event(WbEvent::Text { id, text, parent: None }));
                }
                if self.thought.is_none() {
                    let id = self.block("thought");
                    self.thought = Some((id, String::new()));
                }
                if let Some((_, so_far)) = &mut self.thought {
                    so_far.push_str(&chunk());
                }
                out
            }
            "tool_call" | "tool_call_update" => self.tool(update, false),
            "usage_update" if self.profile.collects_usage() => {
                if let Some(size) = update.get("size").and_then(Value::as_u64) {
                    self.context_window = Some(size);
                }
                Vec::new()
            }
            "plan" => {
                let mut out = self.end_text();
                let todos: Vec<Value> = update
                    .get("entries")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|entry| {
                        let content = entry.get("content").and_then(Value::as_str).unwrap_or("");
                        json!({ "content": content, "status": entry.get("status"), "activeForm": content })
                    })
                    .collect();
                let id = self.block("plan");
                out.push(Out::Event(WbEvent::Tool {
                    id: id.clone(),
                    name: "TodoWrite".into(),
                    input: json!({ "todos": todos }),
                    parent: None,
                }));
                out.push(Out::Event(WbEvent::ToolResult {
                    id,
                    output: "Plan updated.".into(),
                    images: Vec::new(),
                    is_error: false,
                    truncated: false,
                    parent: None,
                }));
                out
            }
            _ => Vec::new(),
        });
        if out.iter().any(|out| matches!(out, Out::Event(_) | Out::Delta { .. })) {
            self.own_output();
        }
        out
    }
}

impl Driver {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn read_after_exit(&mut self, line: &str) -> Vec<Out> {
        self.read_frame(line, true)
    }

    fn read_frame(&mut self, line: &str, draining: bool) -> Vec<Out> {
        if self.closed {
            return Vec::new();
        }
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return if !draining && self.profile.is_generic() && !self.asked.is_empty() {
                self.reject_generic_run("The agent sent invalid JSON.")
            } else {
                Vec::new()
            };
        };
        let method = field(&message, "method");
        if draining && method == Some(wire::PERMISSION_METHOD) {
            return Vec::new();
        }
        if self.profile.is_generic()
            && let Some(out) = self.reject_generic_frame(&message)
        {
            return out;
        }
        #[cfg(feature = "grok")]
        if self.profile.plan_usage().is_some()
            && method.is_none()
            && let Some(id) = message
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| id.strip_prefix("nexus-billing-"))
                .and_then(|id| id.parse().ok())
        {
            return vec![self.billing_answer(id, &message)];
        }
        let rpc = message.get("id").cloned();
        match (method, rpc) {
            // the agent's own request: an approval, or something this client does not offer.
            (Some(wire::PERMISSION_METHOD), Some(rpc)) => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                self.approve(rpc, &params, true)
            }
            (Some(_), Some(rpc)) => vec![Out::Reply(
                json!({ "jsonrpc": "2.0", "id": rpc, "error": { "code": NO_SUCH_METHOD, "message": format!("Nexus does not offer this to {}.", self.profile.name) } })
                    .to_string(),
            )],
            (Some("session/update"), None) => {
                let Some(update) = message.pointer("/params/update") else {
                    return Vec::new();
                };
                let params = &message["params"];
                if field(update, "sessionUpdate") == Some("available_commands_update") {
                    return self.advertised_commands(params, update);
                }
                if self.profile.is_generic() && !self.matches_session(params) {
                    return Vec::new();
                }
                if field(update, "sessionUpdate") == Some("config_option_update") {
                    self.config_updated(update);
                    return Vec::new();
                }
                // A load replays the conversation the session's log already holds.
                if self.loading || (self.profile.is_generic() && self.prompt_state == PromptState::Idle) {
                    return Vec::new();
                }
                self.update(update)
            }
            (Some(method), None) => self.app_discovery_update(method, &message["params"]).into_iter().collect(),
            (None, Some(rpc)) => rpc.as_u64().map(|id| self.answered(id, &message)).unwrap_or_default(),
            (None, None) => Vec::new(),
        }
    }
}

impl Protocol for Driver {
    fn require_launch_model(&mut self, model: &str) {
        if !self.profile.is_generic() {
            self.wanted_model = Some(model.into());
            self.required_launch_model = true;
        }
    }

    fn agent_temp_dir(&mut self, path: PathBuf) {
        self.agent_temp_dir = path;
    }

    fn session_mcp(&mut self, mcp: SessionMcp) {
        self.mcp = mcp;
    }

    fn startup_instructions(&mut self, instructions: StartupInstructions) {
        self.startup_instructions = instructions;
    }

    fn app_http_capability(&mut self, probe: AppHttpProbe) {
        self.app_http_capability = Some(probe);
    }

    fn app_http_discovery(&mut self, discovered: Arc<AtomicBool>) {
        self.app_http_discovery = Some(discovered);
    }

    fn open(&mut self) -> Vec<Out> {
        if let Some(reason) = self.refused.take() {
            return Driver::fail(reason);
        }
        vec![self.request(Asked::Initialize, "initialize", initialize_params())]
    }

    #[cfg(feature = "grok")]
    fn plan_poll_at(&self) -> Option<tokio::time::Instant> {
        self.profile.plan_usage()?;
        self.session.as_ref()?;
        if self.settling != 0
            || self.closed
            || (self.confirming_opening_mode()
                && (self.in_force.1 != self.mode
                    || self.asked.values().any(|asked| matches!(asked, Asked::Mode { .. }))))
        {
            return None;
        }
        self.plan_poll.due(tokio::time::Instant::now())
    }

    #[cfg(feature = "grok")]
    fn poll_plan(&mut self) -> Vec<Out> {
        let now = tokio::time::Instant::now();
        self.plan_poll.expire(now);
        if self
            .plan_poll_at()
            .is_some_and(|due| due <= tokio::time::Instant::now())
        {
            self.next_rpc += 1;
            self.plan_poll.send(self.next_rpc, now);
            return vec![Out::Reply(
                json!({
                    "jsonrpc":"2.0", "id": format!("nexus-billing-{}", self.next_rpc),
                    "method":crate::plans::grok::METHOD, "params":{}
                })
                .to_string(),
            )];
        }
        Vec::new()
    }

    #[cfg(feature = "grok")]
    fn plan_version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    fn say_with_seq(&mut self, say: Say, _seq: Option<i64>) -> Vec<Out> {
        if let Say::LinkedSteer { seq, text, .. } = say {
            return self.steer(SteerOrigin::Linked(seq), text);
        }
        if self.closed {
            return Vec::new();
        }
        let ack = |request: String| {
            vec![Out::Ack {
                request_id: request,
                error: None,
            }]
        };
        let refuse = |request: String, what: &str| {
            vec![Out::Answered {
                request_id: request,
                result: Err(format!("{} does not support {what} in Nexus yet.", self.profile.name)),
            }]
        };
        match say {
            Say::LinkedSteer { .. } => unreachable!("handled above"),
            Say::Steer {
                text,
                person: false,
                images,
                ..
            } if images.is_empty() && self.steering.supports_steering() && (self.running || self.own_turn) => {
                self.steer(SteerOrigin::Notice, text)
            }
            Say::Steer {
                text,
                images,
                person,
                setup_authority,
            } if self.running => {
                let queued = crate::driver::QueuedTurn::steer(person, &text, setup_authority);
                self.waiting.push_back((text, images));
                vec![Out::TurnQueued(queued)]
            }
            Say::User { text, images } if self.running => {
                self.waiting.push_back((text, images));
                vec![Out::TurnQueued(crate::driver::QueuedTurn::DriverInput(None))]
            }
            Say::User { text, images } | Say::Steer { text, images, .. } => self.prompt(text, images),
            Say::Interrupt { request } => {
                let mut out = self.cancel();
                // A turn the agent started itself has no answer to end it: Stop ends it here.
                if self.own_turn && !self.running {
                    out.extend(self.end_own_turn(true));
                }
                // A turn that never reached the agent ends here, and the message queued behind it runs next.
                if self.deferred.take().is_some() {
                    self.echo = None;
                    self.running = false;
                    self.started = None;
                    out.push(Out::Result {
                        total_cost_usd: None,
                        duration_ms: 0,
                        error: None,
                        interrupted: true,
                        context_window: self.context_window,
                    });
                    if let Some((text, images)) = self.waiting.pop_front() {
                        out.extend(self.prompt(text, images));
                    }
                }
                out.extend(ack(request));
                out
            }
            Say::Mode { request, mode } => {
                match self.profile.modes {
                    None => {
                        return vec![Out::Ack {
                            request_id: request,
                            error: Some(format!(
                                "{} does not support changing modes in Nexus yet.",
                                self.profile.name
                            )),
                        }];
                    }
                    Some(modes) if (modes.requested)(mode, self.auto_offered).is_none() => {
                        return vec![Out::Ack {
                            request_id: request,
                            error: Some(format!("{} does not offer this permission mode.", self.profile.name)),
                        }];
                    }
                    Some(modes) if (modes.at_start)(self.started_mode, mode) => {
                        return vec![Out::Ack {
                            request_id: request,
                            error: Some(crate::harness::mode_restart_notice(&self.profile.name)),
                        }];
                    }
                    Some(_) => {}
                }
                self.mode = mode;
                self.set_mode(mode, Some(request.clone()))
                    .map(|out| vec![out])
                    .unwrap_or_else(|| ack(request))
            }
            Say::Model { request, .. } | Say::Effort { request, .. } | Say::Fast { request, .. }
                if self.profile.is_generic() =>
            {
                vec![Out::Ack {
                    request_id: request,
                    error: Some(format!("{} manages this setting.", self.profile.name)),
                }]
            }
            // Back to the default: the agent's own default, once it named it; a conversation not open yet opens on it.
            Say::Model { request, model: None } => {
                self.wanted_model = None;
                match self
                    .default_model
                    .clone()
                    .filter(|model| self.model.as_ref() != Some(model))
                {
                    Some(model) => {
                        let asked = Asked::model(Some(request.clone()), &model);
                        self.set_option(asked, "model", &model)
                            .map(|out| vec![out])
                            .unwrap_or_else(|| ack(request))
                    }
                    None => ack(request),
                }
            }
            Say::Model {
                request,
                model: Some(model),
            } => {
                let model = self.model_value(&model);
                let asked = Asked::model(Some(request.clone()), &model);
                match self.set_option(asked, "model", &model) {
                    Some(out) => vec![out],
                    // Asked for as the conversation opens.
                    None => {
                        self.wanted_model = Some(model);
                        ack(request)
                    }
                }
            }
            Say::Effort { request, effort } => {
                let pick = match effort {
                    None => LevelPick::Default,
                    Some(effort) => match self.thought_level(effort) {
                        Some(value) => LevelPick::Explicit(value),
                        None => return self.level_answered(Some(request), Err(self.unsupported_level().into())),
                    },
                };
                if self.session.is_none() {
                    self.effort = effort;
                    ack(request)
                } else {
                    self.set_level(Some(request), pick)
                }
            }
            // Only "off" reaches here: fast mode is Claude Code's.
            Say::Fast { request, .. } => ack(request),
            Say::Allow {
                request_id, remember, ..
            } => self.resolve_approval(&request_id, true, remember.as_ref()),
            // The workbench queues the person's reason separately.
            Say::Deny { request_id, .. } => self.resolve_approval(&request_id, false, None),
            Say::ForgetInspection { .. } | Say::Rename { .. } => Vec::new(),
            Say::Compact { request, .. } => refuse(request, "compaction"),
            Say::Inspect { request, .. } => refuse(request, "metadata reads"),
            Say::TaskStop { request, .. } | Say::TaskBackground { request, .. } | Say::TaskOutput { request, .. } => {
                refuse(request, "task controls")
            }
        }
    }

    fn read(&mut self, line: &str) -> Vec<Out> {
        self.read_frame(line, false)
    }

    fn live_steering(&self) -> Option<bool> {
        Some(self.steering.supports_steering())
    }

    fn quiet_after(&self) -> Option<Duration> {
        self.own_turn_settled().then_some(self.profile.own_turn_quiet)
    }

    fn quiet(&mut self) -> Vec<Out> {
        if !self.own_turn_settled() {
            return Vec::new();
        }
        self.end_own_turn(false)
    }
}

#[cfg(test)]
mod tests;
