//! What the workbench says to a running agent and what it hears back, whichever agent it is: Claude Code
//! ([`crate::claude`]) or Codex ([`crate::codex`]). Each agent's [`Protocol`] writes a [`Say`] as the lines its stdin
//! takes and reads each line of its stdout as [`Out`]s, so the rest of the workbench never sees a protocol.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::event::{
    AgentCapabilities, Effort, Image, PLAN_TOOL, PermissionMode, QUESTION_TOOL, SessionAgent, Usage, Via, WbEvent,
};
use crate::harness::{Harness, RunFacts, ToolNames, harness};

/// The most output an agent tool result keeps in its event.
pub const MAX_TOOL_OUTPUT: usize = 64 * 1024;

pub(crate) fn cap(text: String) -> (String, bool) {
    if text.len() <= MAX_TOOL_OUTPUT {
        return (text, false);
    }
    let mut end = MAX_TOOL_OUTPUT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// The desktop can show structured questions and return the person's answer to the same call.
pub const QUESTION_GUIDANCE: &str = "When you need a decision from the person, use your structured user-input tool instead of listing choices only in prose. Wait for required answers before dependent work. Continue independent work only when the question supports nonblocking input. Never treat an unanswered question as approval.";

/// Desktop pages use the app's built-in MCP publisher and sign-in. The standalone CLI can name another Gateway,
/// so its publishing instructions must not enter a desktop session.
pub const PAGE_INSTRUCTIONS: &str = include_str!("page-instructions.txt").trim_ascii_end();

/// Requested websites should reach a running result beside the conversation. A server the agent starts only to check
/// its own output (an HTML file served for a screenshot) must not outlive the check, or it holds the port and runs on.
pub const WEB_OUTPUT_GUIDANCE: &str = "When asked to build a website or web app, create the working result, start its local server, and print its complete HTTP or HTTPS localhost URL. Keep the server running so Nexus can show the result beside the conversation. Any other server you start is temporary, such as one that serves an HTML file so you can check or screenshot it. Stop a temporary server as soon as the check ends and before you reply, and make sure its process exited. Verify the result with the Nexus browser tools when agent control is allowed. Never claim browser verification without using those tools. Ordinary questions need only a conversational answer.";

/// Proof the person sees in the reply: screenshots and short videos, saved in the project and linked, show
/// inline in Nexus ([`crate::output_media`] sets the types and caps named here).
pub const MEDIA_GUIDANCE: &str = "When the person asks to see the work, such as a screenshot or a video of a feature, save each file under `.nexus/artifacts/` in the project. Before the first file, make sure that the file at `git rev-parse --git-path info/exclude` has the line `.nexus/artifacts/`, so git ignores the folder. Do not change `.gitignore` for this. In your reply, link each file with its path from the folder you started in: `![Login page](.nexus/artifacts/login.png)` for an image, `[Login flow](.nexus/artifacts/login.webm)` for a video. Nexus shows PNG, JPEG, GIF and WebP images up to 10 MB and MP4, WebM and MOV videos up to 50 MB in the reply. Keep each video shorter than 60 seconds. With the Nexus browser tools, give `browser_screenshot` a `filename` such as `login.png`: it saves the capture under `.nexus/artifacts/` and its result names the saved path to link. An image a tool shows you is not a file in the project: link only a path under `.nexus/artifacts/` that a tool saved or that you saved. With the Playwright browser tools, give `browser_take_screenshot` a `filename` under `.nexus/artifacts/`. To record when the tools have `browser_start_video`, call it with a `filename` under `.nexus/artifacts/`, do the steps, then call `browser_stop_video`. When `ffmpeg` is available, use it to cut a long video or to make a GIF. Never claim that a file shows the result before you saved it.";

/// Files the person keeps: on a cloud machine the host names a folder in `NEXUS_OUTPUTS_DIR` and copies each file
/// saved there to Nexus, where the person downloads it from the session after the machine sleeps.
pub const OUTPUTS_GUIDANCE: &str = "When the variable `NEXUS_OUTPUTS_DIR` is set, save each file the person asked for or should keep, such as a PDF, a report, a data export or a built document, in that folder. Nexus keeps a copy of each file there, and the person downloads it from the session after this machine stops. Keep the source files in the project, and save only the finished files there. Save a file again under the same name to replace it. Files over 1 GB and hidden files are not copied. When you saved a file there, tell the person its name.";

/// A file an answer names opens in the Workbench on a click, and following the agent opens a linked one on its own.
/// Both read the path from the folder the session started in, so a bare name or a path from another folder opens
/// "File not found".
pub const FILE_LINK_GUIDANCE: &str = "Nexus opens each file your reply links or names in code, so write a path that leads to it. Use the path from the folder you started in, such as `[side_pane.rs](src/workspace/side_pane.rs:42)`, even after you changed folder. Never shorten it to the file name alone. Use the absolute path for a file outside that folder, and never a path inside a sandbox that the person cannot reach. Link a file only after you saved it, and do not link a file you deleted or moved. Write an example path that names no real file in a fenced code block.";

/// Commands use the desktop's execution broker even when they need no approval.
pub const TERMINAL_GUIDANCE: &str = include_str!("terminal/instructions.txt").trim_ascii_end();

/// How an agent finds another of the app's sessions (by its branch, its pull requests, or a pull request's owner) and
/// reaches it by id, and starts an independent one: the `nexus` CLI's `sessions` commands, through the app's Outside
/// access. No tool of its own, and no live list of sessions in the prompt. Said to every agent whose prompt the
/// workbench builds, with or without the subsession tools; an agent with its own prompt (`Instructions::OwnPrompt`:
/// Nexus) does not get it. When to archive or hand off is in the subsession tools' own text.
pub const SESSIONS_GUIDANCE: &str = "Your session's id is `$NEXUS_SESSION_ID`. `nexus sessions list --json` shows each session's id, branch, pull requests and whether you can reach it. `nexus sessions list --pr <url>` names a pull request's owner. Address a session by its id: `nexus sessions send <id> \"<message>\"`. Use start_session for coordinated work, even if the person says \"new session\", and in another trusted project. If it refuses the project, tell the person why and wait. Without start_session, or for a session the person owns, run `nexus sessions start \"<prompt>\" --project <owner/repo or the project's folder>`. From a worktree, always pass --project. Before a hand-over, first commit your work on its branch and name the branch in its prompt. For its result, ask for a report to `$NEXUS_SESSION_ID` or run `nexus sessions wait <id>`.";

/// Nexus changes every week, so an agent answers questions about Nexus itself from its docs, read with the built-in
/// server's docs tools (`nexus_client::mcp_docs`), not from what its model remembers. An agent with its own prompt
/// (`Instructions::OwnPrompt`: Nexus) does not get it.
pub const SELF_KNOWLEDGE_GUIDANCE: &str = "You are running inside Nexus, the open-source coding agent for ambitious teams (https://nexus.inc). When the person asks about Nexus itself, such as its apps, sessions, cloud machines, Artifacts, connectors, plans or pricing, answer from the Nexus docs, not from memory, because Nexus changes every week. Call `search_nexus_docs` to find the page, then `read_nexus_docs` to read it. If the docs do not answer the question, say so and link https://nexus.inc/docs.";

/// What the workbench adds to every agent's system prompt: Claude Code's `--append-system-prompt`, Codex's
/// `developerInstructions`. The commit trailer's note holds with or without the hook (only some accounts get it), so every session gets it.
pub fn instructions() -> String {
    let commits = nexus_client::commit_trailer::INSTRUCTIONS;
    let browser = crate::browser_routing::GUIDANCE;
    format!(
        "{QUESTION_GUIDANCE}\n\n{SELF_KNOWLEDGE_GUIDANCE}\n\n{WEB_OUTPUT_GUIDANCE}\n\n{MEDIA_GUIDANCE}\n\n{OUTPUTS_GUIDANCE}\n\n{FILE_LINK_GUIDANCE}\n\n{TERMINAL_GUIDANCE}\n\n{SESSIONS_GUIDANCE}\n\n{browser}\n\n{commits}\n\n{PAGE_INSTRUCTIONS}"
    )
}

/// Session guidance for the built-in Nexus and browser servers.
pub fn session_tool_instructions() -> String {
    session_tool_instructions_with(ToolNames::Bare)
}

pub(crate) fn session_tool_instructions_with(names: ToolNames) -> String {
    session_tool_instructions_for(names, None)
}

/// Adds guidance for the app tools granted to this session, using the agent's tool names.
pub(crate) fn session_tool_instructions_for(names: ToolNames, tools: Option<crate::orchestra::Toolsets>) -> String {
    let mut text = render_session_tool_instructions(crate::browser_routing::GUIDANCE, PAGE_INSTRUCTIONS);
    if matches!(names, ToolNames::ServerQualified) {
        text = qualify_session_tool_names(text);
        if tools.is_some_and(|tools| tools.crew) {
            text = qualify_app_tool_names(&text);
        }
    }
    if let Some(tools) = tools {
        use crate::orchestra::{CREW_INSTRUCTIONS, REPORT_INSTRUCTIONS, TERMINAL_INSTRUCTIONS};

        for section in [
            tools.crew.then_some(CREW_INSTRUCTIONS),
            tools.report.then_some(REPORT_INSTRUCTIONS),
            tools.terminal.then_some(TERMINAL_INSTRUCTIONS),
        ]
        .into_iter()
        .flatten()
        {
            text.push_str("\n\n");
            if matches!(names, ToolNames::ServerQualified) {
                text.push_str(&qualify_app_tool_names(&qualify_session_tool_names(section.to_owned())));
            } else {
                text.push_str(section);
            }
        }
    }
    text
}

fn qualify_app_tool_names(text: &str) -> String {
    let spans = text.split_inclusive(|ch| !tool_name_char(ch)).map(|span| {
        let word = span.trim_end_matches(|ch| !tool_name_char(ch));
        let app_tool = crate::orchestra::tools::NAMES.contains(&word)
            || word == crate::orchestra::tools::REPORT
            || crate::terminal::NAMES.contains(&word);
        (span, app_tool)
    });
    qualify_tool_names(spans, crate::orchestra::SERVER)
}

fn builtin_tool_names() -> impl Iterator<Item = &'static str> {
    use crate::app_tools::{PULL_WATCH_TOOL_NAMES, SECRET_TOOL_NAME};
    use nexus_client::mcp_catalog::{ASK_TOOL_NAME, DOCS_TOOL_NAMES, tool_names};

    tool_names()
        .iter()
        .map(String::as_str)
        .chain([ASK_TOOL_NAME, SECRET_TOOL_NAME, crate::app_tools::RELEASE_TOOL_NAME])
        .chain(DOCS_TOOL_NAMES)
        .chain(PULL_WATCH_TOOL_NAMES)
        .chain(nexus_agent_memory::tools::NAMES)
}

fn qualify_session_tool_names(mut text: String) -> String {
    use crate::mcp_servers::{BROWSER, BUILTIN};

    // Qualify exact backticked Nexus names, regardless of other backticks in the text.
    for name in builtin_tool_names() {
        let bare = format!("`{name}`");
        if text.contains(&bare) {
            text = text.replace(&bare, &format!("`{BUILTIN}__{name}`"));
        }
    }

    let browser_tools = crate::browser_routing::tool_definitions();
    qualify_tool_names(
        text.split_inclusive(|ch| !tool_name_char(ch)).map(|span| {
            let word = span.trim_end_matches(|ch| !tool_name_char(ch));
            (
                span,
                browser_tools.iter().any(|tool| tool["name"].as_str() == Some(word)),
            )
        }),
        BROWSER,
    )
}

fn tool_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')
}

fn qualify_tool_names<'a>(spans: impl Iterator<Item = (&'a str, bool)>, server: &str) -> String {
    let mut text = String::new();
    for (span, is_tool) in spans {
        if is_tool {
            text.push_str(server);
            text.push_str("__");
        }
        text.push_str(span);
    }
    text
}

fn render_session_tool_instructions(browser: &str, pages: &str) -> String {
    let commits = nexus_client::commit_trailer::INSTRUCTIONS;
    format!(
        "{SELF_KNOWLEDGE_GUIDANCE}\n\n{WEB_OUTPUT_GUIDANCE}\n\n{MEDIA_GUIDANCE}\n\n{OUTPUTS_GUIDANCE}\n\n{FILE_LINK_GUIDANCE}\n\n{SESSIONS_GUIDANCE}\n\n{browser}\n\n{commits}\n\n{pages}"
    )
}

/// [`instructions`] as a file in `dir`, for Claude Code's `--append-system-prompt-file`. They span several lines, and
/// Windows can't take a line break in an argument to a batch file: Rust refuses to start one with it (CVE-2024-24576),
/// and npm installs Claude Code as `claude.cmd`. Named by its content, so app versions that say different things never
/// share a file, and one already there with the same bytes is left alone (a running agent may be reading it). Written
/// under another name and renamed into place, so a launch at the same moment never reads half of it.
pub fn instructions_file(dir: &Path) -> std::io::Result<PathBuf> {
    instructions_file_with(dir, None)
}

/// [`instructions_file`] with `extra` after the instructions: a project's own instructions, when Claude Code will not
/// load them itself ([`crate::claude_trust::project_instructions`]).
pub fn instructions_file_with(dir: &Path, extra: Option<&str>) -> std::io::Result<PathBuf> {
    match extra {
        Some(extra) => instructions_file_with_text(dir, &format!("{}\n\n{extra}", instructions())),
        None => instructions_file_with_text(dir, &instructions()),
    }
}

pub(crate) fn instructions_file_with_text(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, text.as_bytes()).simple();
    let path = dir.join(format!("instructions-{id}.md"));
    let written = || std::fs::read(&path).is_ok_and(|bytes| bytes == text.as_bytes());
    if written() {
        return Ok(path);
    }
    std::fs::create_dir_all(dir)?;
    let staged = dir.join(format!(".instructions-{id}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&staged)?;
    let wrote = file.write_all(text.as_bytes());
    drop(file);
    if let Err(error) = wrote {
        let _ = std::fs::remove_file(&staged);
        return Err(error);
    }
    let renamed = std::fs::rename(&staged, &path);
    if renamed.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    match renamed {
        Ok(()) => Ok(path),
        // Windows refuses to replace a file another process has open: one with the right bytes will do.
        Err(_) if written() => Ok(path),
        Err(error) => Err(error),
    }
}

/// What the workbench asks of the running agent. `request` ids come back in [`Out::Ack`].
#[derive(Debug, Clone, PartialEq)]
pub enum Say {
    /// Drop metadata request bookkeeping after cancellation. Writes nothing to the runtime.
    ForgetInspection {
        request: String,
    },
    /// Read metadata through this process, without creating a turn.
    Inspect {
        request: String,
        field: &'static str,
        cursor: Option<String>,
    },
    /// A native history operation, never an ordinary model prompt.
    Compact {
        request: String,
        instructions: Option<String>,
    },
    User {
        text: String,
        images: Vec<Image>,
    },
    /// Claude Code's own `/rename <name>` for the session's accepted name: it takes it at once, with no model turn.
    Rename {
        name: String,
    },
    /// A message for the turn under way, to take in as it goes ("Send now"); with no turn under way, it starts one.
    /// `person`: the person's message, not Nexus's own notice ([`crate::Workbench::steer_notice`]). A driver that
    /// refuses the steer says it back in [`Out::TurnQueued`].
    Steer {
        text: String,
        images: Vec<Image>,
        person: bool,
        /// Desktop settings authority attached to this exact message by Workbench.
        setup_authority: Option<crate::app_actions::setup_rights::Authority>,
    },
    /// A linked session's message or inbox nudge. Its refusal leaves the message in the inbox.
    LinkedSteer {
        seq: i64,
        text: String,
        setup_authority: Option<crate::app_actions::setup_rights::Authority>,
    },
    Interrupt {
        request: String,
    },
    Mode {
        request: String,
        mode: PermissionMode,
    },
    Model {
        request: String,
        model: Option<String>,
    },
    Effort {
        request: String,
        effort: Option<Effort>,
    },
    /// Fast mode on or off: Claude Code's ([`crate::claude::set_fast`]) or Codex's service tier. Only a session
    /// [`fast_allowed`] is sent one.
    Fast {
        request: String,
        on: bool,
    },
    /// Allows what the agent asked about (`input`, with `answers` for a question), remembering `remember`: one of the
    /// approval's suggestions.
    Allow {
        request_id: String,
        input: Value,
        answers: Option<Map<String, Value>>,
        remember: Option<Value>,
    },
    /// Denies it; `message` is the person's reason, if they gave one.
    Deny {
        request_id: String,
        message: Option<String>,
    },
    /// Stops one task: a sub-agent or a background command. The answer comes back in [`Out::Answered`].
    TaskStop {
        request: String,
        task_id: String,
    },
    /// Moves the foreground command of this tool call to the background; answered in [`Out::Answered`].
    TaskBackground {
        request: String,
        tool_use_id: String,
    },
    /// Reads a background command's output; answered in [`Out::Answered`].
    TaskOutput {
        request: String,
        task_id: String,
    },
}

/// Who supplied the input that must run in a reserved turn.
#[derive(Debug, Clone, PartialEq)]
pub enum QueuedTurn {
    /// A person's input already queued in the driver, with its own Desktop authority.
    DriverInput(Option<crate::app_actions::setup_rights::Authority>),
    Notice(String),
}

impl QueuedTurn {
    pub(crate) fn steer(
        person: bool,
        text: &str,
        setup_authority: Option<crate::app_actions::setup_rights::Authority>,
    ) -> Self {
        if person {
            Self::DriverInput(setup_authority)
        } else {
            Self::Notice(text.into())
        }
    }
}

/// The source of input the agent confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputOrigin {
    /// A person's or linked session's message, identified by its event sequence.
    Message(i64),
    /// A notice identified by the text Workbench sent.
    Notice(String),
}

/// What one line of the agent's output means for the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// The live runtime cannot take the prepared app server. Revoke the grant before opening the session.
    AppToolsUnavailable,
    /// Runtime observations. The workbench whitelists fields before storing or displaying them.
    Observe(Value),
    /// A navigation title from the session's own agent. Manual titles always win.
    Title(String),
    /// An event for the session's log.
    Event(WbEvent),
    /// A running task's update as the agent reports it (a `task` event with `detail.progress`): the core merges it into
    /// its record and decides whether it reaches the log (agents.rs).
    Progress(WbEvent),
    /// Streamed text of the message block `id` so far, for the screen only. `parent`: the sub-agent's tool call.
    /// The text is append-mostly: the screen gets only the new tail while it extends what was sent, else the whole text.
    Delta {
        id: String,
        text: String,
        parent: Option<String>,
    },
    /// Withdraw an exact draft. The producer must stop streaming the withdrawn item.
    WithdrawDraft { id: String, parent: Option<String> },
    /// The conversation is live under this id, on this model, with this version of the agent.
    Init {
        native_id: String,
        model: Option<String>,
        version: Option<String>,
    },
    /// One API call finished: what it used. `parent` is the sub-agent's tool call, if any.
    Call {
        model: String,
        usage: Usage,
        parent: Option<String>,
    },
    /// The input needs its own turn. Reserve it before the active turn ends.
    TurnQueued(QueuedTurn),
    /// The agent's admission decision for a linked steer. A read receipt can come later.
    LinkedSteer { seq: i64, taken: bool },
    /// The provider injected a notice into the running prompt.
    NoticeInjected { text: String },
    /// The turn about to end failed on a passing fault at the agent's provider (`provider_retry`): it runs again by
    /// itself. Comes right before its `Result`.
    Busy(crate::provider_retry::Busy),
    /// The turn ended. `total_cost_usd` counts every turn of this process so far, when the agent reports it.
    Result {
        total_cost_usd: Option<f64>,
        duration_ms: u64,
        error: Option<String>,
        interrupted: bool,
        context_window: Option<u64>,
    },
    /// The agent answered one of our requests.
    Ack { request_id: String, error: Option<String> },
    /// The agent answered a request about one task (`Say::TaskStop`, `TaskBackground`, `TaskOutput`): what it said, or why it refused. A refusal the
    /// protocol makes itself, without asking the agent, comes back the same way.
    Answered {
        request_id: String,
        result: Result<Value, String>,
    },
    /// The agent withdrew an approval it asked for (the turn was interrupted).
    Cancelled { request_id: String },
    /// A line to write to the agent at once.
    Reply(String),
    /// A billing reply, including an ignored reply that must not extend a turn.
    #[cfg(feature = "grok")]
    PlanReply(Option<crate::plans::grok::BillingReply>),
    /// Claude Code's `rate_limit_event` (Codex's `account/rateLimits/updated`): how much of the plan's five-hour
    /// (`session`) and weekly limits the last call left used, 0 to 100, and when each window resets (epoch
    /// milliseconds) when the agent said. `refused`: the call hit a limit, which resets at `resets_at`.
    RateLimit {
        session: Option<f64>,
        weekly: Option<f64>,
        session_resets: Option<i64>,
        weekly_resets: Option<i64>,
        refused: bool,
        resets_at: Option<i64>,
    },
    /// Work the agent left running past its turn (a background shell or sub-agent) started, ended, or is now exactly
    /// this list. While any runs, the agent is not idle.
    Background(Background),
    /// A running sub-agent now has a protocol target for Stop. The core uses this to stop background work.
    TaskReady(String),
    /// The conversation cannot go on in this process: close the agent's input, so it ends.
    Close,
    /// Where the agent's own conversation now stands, for a revert to go back to: Claude Code's latest message in the
    /// main conversation (its `uuid`), or the Codex turn under way.
    Cursor(String),
    /// The agent took one of the person's messages into its conversation: Claude Code echoed it
    /// (`--replay-user-messages`), or Codex recorded it as a `userMessage` item. `texts`: its text parts (Codex joins a
    /// message sent before its turn was named into the one before, so one echo can hold two).
    Taken { texts: Vec<String> },
    /// The agent confirmed inputs whose origins the protocol can identify.
    InputConfirmed { origins: Vec<InputOrigin> },
    /// Antigravity: whether agy offers its `auto` mode on this sign-in, as its session's answer or its refusal of
    /// `auto` said. Its next start's arguments depend on it ([`crate::harness::antigravity::args`]).
    AutoOffered(bool),
}

/// A change to the agent's background work, by task id.
#[derive(Debug, Clone, PartialEq)]
pub enum Background {
    Started(String),
    Ended(String),
    /// Every task still running.
    Now(Vec<String>),
}

/// One agent's protocol, for one run of its process.
pub trait Protocol: Send {
    /// The MCP servers the host launched this run with, for an agent that takes them in its session
    /// ([`crate::mcp_servers::session_entries`]). Comes after [`Protocol::open`] and before the agent's first line is
    /// read, so before the conversation opens; other agents ignore it.
    fn session_mcp(&mut self, _mcp: crate::mcp_servers::SessionMcp) {}
    /// Instructions for the ACP session, resolved after the host grants its tools.
    fn startup_instructions(&mut self, _instructions: crate::acp::StartupInstructions) {}
    /// The capability checked for the installed binary before configuring the app's HTTP server.
    fn app_http_capability(&mut self, _probe: crate::acp::AppHttpProbe) {}
    /// Evidence that a run's authenticated MCP server was asked for its tools.
    fn app_http_discovery(&mut self, _discovered: std::sync::Arc<std::sync::atomic::AtomicBool>) {}
    /// The temporary directory resolved from the child process's launch environment.
    fn agent_temp_dir(&mut self, _path: PathBuf) {}
    /// The model the host resolved for this run (for example, after Auto routing).
    fn launch_model(&mut self, _model: &str) {}
    /// A saved server's native model reference must be active before the first prompt.
    fn require_launch_model(&mut self, _model: &str) {}
    /// What starts the conversation, before any message.
    fn open(&mut self) -> Vec<Out>;
    /// This protocol can run a steer as a new prompt without reserving its own turn.
    fn can_run_unreserved_steer(&self) -> bool {
        false
    }

    /// Send input that has no stored event sequence.
    fn say(&mut self, say: Say) -> Vec<Out> {
        self.say_with_seq(say, None)
    }

    /// Send input with its stored event sequence, when the input has one.
    fn say_with_seq(&mut self, say: Say, seq: Option<i64>) -> Vec<Out>;
    /// One line of the agent's stdout.
    fn read(&mut self, line: &str) -> Vec<Out>;
    /// The stored inputs that the workbench matched to a text receipt.
    fn text_receipt(&mut self, _seqs: &[i64]) {}
    /// Absolute deadline for the next billing request or reply timeout.
    fn plan_poll_at(&self) -> Option<tokio::time::Instant> {
        None
    }
    /// Send a due billing request or clear an expired one.
    fn poll_plan(&mut self) -> Vec<Out> {
        Vec::new()
    }
    #[cfg(feature = "grok")]
    fn plan_version(&self) -> Option<&str> {
        None
    }
    /// The live protocol's steering capability when it negotiates or selects one.
    fn live_steering(&self) -> Option<bool> {
        None
    }
    fn quiet_after(&self) -> Option<std::time::Duration> {
        None
    }
    /// The agent said nothing for [`Protocol::quiet_after`] since its last line.
    fn quiet(&mut self) -> Vec<Out> {
        Vec::new()
    }
}

/// How a session's agent process starts.
#[derive(Debug, Clone, Copy)]
pub struct Start<'a> {
    /// The run uses the person's own sign-in.
    pub on_subscription: bool,
    pub mode: PermissionMode,
    pub model: Option<&'a str>,
    pub effort: Option<Effort>,
    /// Fast mode ([`crate::event::ThreadSummary::fast`]).
    pub fast: bool,
    /// The agent's own id for the conversation.
    pub native_id: &'a str,
    /// The conversation exists: continue it.
    pub resume: bool,
    /// With `resume`: continue it as a new conversation (a fork), leaving the one at `native_id` as it is.
    pub fork: bool,
    pub cwd: &'a str,
    /// A revert took the session back (`Workbench::revert_to_turn`): Claude Code resumes only up to this message,
    /// Codex drops this turn and every later one before its first turn. Only with `resume`.
    pub rewind: Option<&'a str>,
    /// A message edit requires a real cut. Refuse the prompt if the provider cannot rewind.
    pub rewind_required: bool,
    /// [`instructions`] as a file ([`instructions_file`]), for Claude Code; None: they go inline on the command line,
    /// which a batch-file install on Windows can't be started with.
    pub instructions: Option<&'a Path>,
    /// Inline launch instructions.
    pub prompt: Option<&'a str>,
    /// The session's name (session_name.rs), which Claude Code gets as `--name`; None: no name.
    pub name: Option<&'a str>,
}

/// The agent's own arguments for one run. `sandbox`: Antigravity's Sandbox switch ([`crate::Host::antigravity_sandbox`]),
/// and `auto`: whether agy offers its `auto` mode, as its last run said ([`Out::AutoOffered`]); the other agents have
/// neither.
pub fn args(agent: SessionAgent, start: &Start, sandbox: bool, auto: Option<bool>) -> Vec<String> {
    let run = RunFacts {
        sandbox,
        auto_offered: auto,
        opencode_mcp_reads: None,
        app_tools: None,
    };
    harness(agent).args(start, &run)
}

pub fn protocol(agent: SessionAgent, start: &Start) -> Box<dyn Protocol> {
    harness(agent).protocol(start)
}

/// What a running agent of this version accepts. None for an older or unknown version: no task control. The oldest
/// versions with task controls are each agent's (`src/harness/<agent>.rs`).
pub fn capabilities(agent: SessionAgent, version: Option<&str>) -> Option<AgentCapabilities> {
    harness(agent).capabilities(version)
}

/// "2.1.292" (or "0.164.0-alpha.1") as numbers; None when it is not a version.
pub(crate) fn semver(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim().split(['-', '+', ' ']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The modes `agent` offers at or below `ceiling`, lowest risk first.
pub(crate) fn modes_within(agent: SessionAgent, ceiling: PermissionMode) -> Vec<PermissionMode> {
    let mut modes: Vec<PermissionMode> = harness(agent)
        .offered_modes()
        .iter()
        .copied()
        .filter(|mode| mode.rank() <= ceiling.rank())
        .collect();
    modes.sort_by_key(|mode| mode.rank());
    modes
}

pub(crate) fn mode_choices(reason: &str, modes: impl Iterator<Item = PermissionMode>) -> String {
    let names: Vec<_> = modes.map(PermissionMode::as_str).collect();
    if names.is_empty() {
        return reason.to_owned();
    }
    format!(
        "{reason} The modes it offers here: permission_mode {}.",
        names.join(" or ")
    )
}

/// Explain unavailable Auto and list the less permissive choices.
pub(crate) fn auto_mode_refusal(
    behavior: &dyn Harness,
    mode: PermissionMode,
    within: &[PermissionMode],
) -> Option<String> {
    if mode != PermissionMode::Auto {
        return None;
    }
    let reason = behavior.no_auto_reason()?;
    let modes = within
        .iter()
        .copied()
        .filter(|mode| mode.rank() < PermissionMode::Auto.rank());
    Some(mode_choices(reason, modes))
}

/// Refuse a mode the agent does not offer before it can start or change a session.
pub(crate) fn check_mode(
    agent: SessionAgent,
    mode: PermissionMode,
    ceiling: Option<PermissionMode>,
) -> Result<(), String> {
    let behavior = harness(agent);
    if behavior.offered_modes().contains(&mode) {
        return Ok(());
    }
    let within = modes_within(agent, ceiling.unwrap_or(PermissionMode::BypassPermissions));
    Err(auto_mode_refusal(behavior, mode, &within)
        .unwrap_or_else(|| format!("{} does not offer this permission mode.", behavior.label())))
}

/// The agent as people name it.
pub fn label(agent: SessionAgent) -> &'static str {
    harness(agent).label()
}

/// Whether a session of `agent` paid `via` may run in fast mode: Claude Code always; Codex only on the person's plan,
/// because Gateway has no price for its `priority` service tier yet.
pub fn fast_allowed(agent: SessionAgent, via: Via) -> bool {
    match agent {
        SessionAgent::Claude => true,
        SessionAgent::Codex => via == Via::Subscription,
        _ => false,
    }
}

/// Whether the workbench answers an ask about `tool` without the person.
/// Nexus answers its own agent's permission asks in Auto and Full access.
/// A question ([`QUESTION_TOOL`]) or a plan ([`PLAN_TOOL`]) is the person's for every agent.
pub fn answers_ask(agent: SessionAgent, mode: PermissionMode, tool: &str) -> bool {
    harness(agent).answers_asks() && mode.allows_unasked() && tool != QUESTION_TOOL && tool != PLAN_TOOL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workbench_answers_only_nexus_agents_permission_asks_in_auto_and_full_access() {
        let modes = [
            PermissionMode::Default,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
            PermissionMode::BypassPermissions,
        ];
        for agent in SessionAgent::ALL {
            for mode in modes {
                for tool in ["Bash", "Edit", "mcp__nexus_app__terminal_run", QUESTION_TOOL, PLAN_TOOL] {
                    let permission = tool != QUESTION_TOOL && tool != PLAN_TOOL;
                    let expected = agent == SessionAgent::Nexus
                        && matches!(mode, PermissionMode::Auto | PermissionMode::BypassPermissions)
                        && permission;
                    assert_eq!(answers_ask(agent, mode, tool), expected, "{agent:?} {mode:?} {tool}");
                }
            }
        }
    }

    /// Antigravity's Sandbox switch and its `auto` answer change only agy's arguments, in every mode.
    #[test]
    fn sandbox_switch_and_auto_change_only_agys_arguments() {
        for mode in [
            PermissionMode::Default,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Auto,
            PermissionMode::BypassPermissions,
        ] {
            let start = Start {
                mode,
                model: Some("m"),
                effort: Some(Effort::High),
                fast: false,
                native_id: "s1",
                resume: true,
                fork: false,
                cwd: "/work",
                rewind: None,
                rewind_required: false,
                on_subscription: false,
                instructions: None,
                prompt: None,
                name: None,
            };
            for sandbox in [true, false] {
                for auto in [None, Some(true), Some(false)] {
                    for agent in [SessionAgent::Claude, SessionAgent::Codex, SessionAgent::Nexus] {
                        assert_eq!(
                            args(agent, &start, sandbox, auto),
                            args(agent, &start, false, None),
                            "{agent:?} {mode:?}"
                        );
                    }
                    assert_eq!(
                        args(SessionAgent::Antigravity, &start, sandbox, auto),
                        crate::harness::antigravity::args(mode, sandbox, auto)
                    );
                }
            }
        }
    }

    /// A session saved in fast mode starts in it: Claude Code's SDK opt-in, on its command line.
    #[test]
    fn a_fast_session_starts_claude_code_in_fast_mode() {
        let mut start = Start {
            mode: PermissionMode::Default,
            model: None,
            effort: None,
            fast: false,
            native_id: "s1",
            resume: false,
            fork: false,
            cwd: "/work",
            rewind: None,
            rewind_required: false,
            on_subscription: false,
            instructions: None,
            prompt: None,
            name: None,
        };
        assert!(!args(SessionAgent::Claude, &start, false, None).contains(&"--settings".to_string()));
        start.fast = true;
        let fast = args(SessionAgent::Claude, &start, false, None);
        assert!(
            fast.windows(2)
                .any(|w| w == ["--settings", crate::claude::FAST_SETTINGS])
        );
    }

    /// A long command in the workbench is watched, not polled or checked with a wake-up: the hook comes first, and a
    /// wake-up is the fallback for what Nexus cannot watch. The sentence names `watch` only as `terminal_run` offers it,
    /// so an agent whose `terminal_run` has none (`terminal::definitions`) is not told to use it.
    #[test]
    fn sessions_are_told_to_watch_a_long_command_and_keep_wake_ups_for_the_rest() {
        let text = instructions();
        let watch = TERMINAL_GUIDANCE
            .lines()
            .find(|line| line.starts_with("When terminal_run offers watch,"))
            .expect("the watch guidance");
        assert!(text.contains(watch));
        assert!(watch.contains("watch set to true"));
        assert!(watch.contains("do not schedule a wake-up to check on it"));
        assert!(watch.contains("only for what Nexus cannot watch"));
        // An agent with no shared terminal is not told about it.
        assert!(!session_tool_instructions().contains("terminal_run"));
    }

    /// Every session with the shared terminal is told to stop what it no longer needs before its turn ends, with the
    /// tool that ends a whole process group, and to mark what must outlive the turn.
    #[test]
    fn sessions_are_told_to_stop_commands_they_leave_running() {
        let text = instructions();
        let cleanup = TERMINAL_GUIDANCE
            .lines()
            .find(|line| line.starts_with("Leave nothing running that nobody needs."))
            .expect("the cleanup guidance");
        assert!(text.contains(cleanup));
        assert!(cleanup.contains("Before you end your turn"));
        assert!(cleanup.contains("terminal_stop"));
        assert!(cleanup.contains("keep_running set to true"));
        assert!(!session_tool_instructions().contains("terminal_stop"));
    }

    #[test]
    fn qualified_session_guidance_names_only_the_expected_tools() {
        use std::collections::BTreeSet;

        let builtin_names: BTreeSet<_> = builtin_tool_names().collect();
        let unknown_page_names: BTreeSet<_> = PAGE_INSTRUCTIONS
            .match_indices('`')
            .filter_map(|(index, _)| PAGE_INSTRUCTIONS[index + 1..].split_once('`').map(|(code, _)| code))
            .filter(|code| {
                code.starts_with(|ch: char| ch.is_ascii_lowercase())
                    && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
                    && code.bytes().any(|byte| byte.is_ascii_uppercase())
                    && !builtin_names.contains(code)
            })
            .collect();
        assert!(
            unknown_page_names.is_empty(),
            "Backticked camelCase names in page guidance must name Nexus tools: {unknown_page_names:?}"
        );

        let text = session_tool_instructions_with(ToolNames::ServerQualified);
        let browser_tools = crate::browser_routing::tool_definitions();
        let bare_names: BTreeSet<_> = builtin_names
            .into_iter()
            .chain(browser_tools.iter().filter_map(|tool| tool["name"].as_str()))
            .filter(|name| text.contains(&format!("`{name}`")))
            .collect();
        assert!(bare_names.is_empty(), "Published tool names left bare: {bare_names:?}");
        let actual: BTreeSet<_> = text
            .split(|ch| !tool_name_char(ch))
            .filter(|word| word.starts_with("nexus__") || word.starts_with("nexus_browser__"))
            .collect();
        let expected = BTreeSet::from([
            "nexus__changePageTrash",
            "nexus__checkPage",
            "nexus__createPage",
            "nexus__getDesignSystem",
            "nexus__getPage",
            "nexus__getPageSource",
            "nexus__read_nexus_docs",
            "nexus__search_nexus_docs",
            "nexus__writePageVersion",
            "nexus_browser__browser_bypass",
            "nexus_browser__browser_click",
            "nexus_browser__browser_open",
            "nexus_browser__browser_read",
            "nexus_browser__browser_screenshot",
            "nexus_browser__browser_type",
        ]);
        assert_eq!(actual, expected, "Qualified tool names in session guidance changed");
        assert!(
            !text.contains("nexus__nexus__"),
            "A Nexus tool name was qualified twice"
        );
        assert!(
            !text.contains("terminal_run"),
            "Session tool guidance names the shared terminal"
        );
    }

    #[test]
    fn session_tool_qualification_survives_stray_backticks_and_uses_both_catalogs() {
        let text = "` stray `createPage` `ask` `remember` `watch_pull_request` `request_secret` \
                    `pageId` `browser_open` browser_take_screenshot playwright__browser_open";
        let expected = "` stray `nexus__createPage` `nexus__ask` `nexus__remember` \
                        `nexus__watch_pull_request` `nexus__request_secret` `pageId` \
                        `nexus_browser__browser_open` browser_take_screenshot playwright__browser_open";
        assert_eq!(qualify_session_tool_names(text.into()), expected);
    }

    #[test]
    fn every_agent_is_told_to_stop_a_server_it_started_only_for_a_check() {
        for text in [instructions(), session_tool_instructions()] {
            assert!(text.contains("Keep the server running"));
            assert!(text.contains("Stop a temporary server as soon as the check ends"));
        }
    }

    #[test]
    fn every_session_is_told_about_pages() {
        let text = instructions();
        assert!(text.starts_with(QUESTION_GUIDANCE));
        assert!(text.ends_with(PAGE_INSTRUCTIONS));
        assert!(text.contains(WEB_OUTPUT_GUIDANCE));
        assert!(text.contains(MEDIA_GUIDANCE));
        assert!(text.contains(OUTPUTS_GUIDANCE));
        assert!(session_tool_instructions().contains(OUTPUTS_GUIDANCE));
        assert!(text.contains(FILE_LINK_GUIDANCE));
        assert!(session_tool_instructions().contains(FILE_LINK_GUIDANCE));
        assert!(text.contains(TERMINAL_GUIDANCE));
        assert!(text.contains(crate::browser_routing::GUIDANCE));
        assert!(text.contains(nexus_client::commit_trailer::INSTRUCTIONS));
        assert!(text.contains("`createPage`") && text.contains("`writePageVersion`"));
        // A working CLI may publish to a different database. It must never be the desktop's publishing route.
        assert!(!text.contains("nexus pages publish") && !text.contains("nexus pages update"));
        // Both drivers send it: Claude Code as its one system-prompt addition, Codex as the thread's instructions.
        let args = crate::claude::args(PermissionMode::Default, None, None, "s1", false, None, None, None);
        let at = args.iter().position(|arg| arg == "--append-system-prompt");
        assert_eq!(at.and_then(|at| args.get(at + 1)), Some(&text));
        assert_eq!(args.iter().filter(|arg| *arg == "--append-system-prompt").count(), 1);
        // From a file, Claude Code reads the same text.
        let dir = std::env::temp_dir().join(format!("wb-instructions-{}", uuid::Uuid::new_v4().simple()));
        let file = instructions_file(&dir).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(std::fs::read_to_string(&file).ok(), Some(text));
        let args = crate::claude::args(
            PermissionMode::Default,
            None,
            None,
            "s1",
            false,
            None,
            Some(&file),
            None,
        );
        let at = args.iter().position(|arg| arg == "--append-system-prompt-file");
        assert_eq!(
            at.and_then(|at| args.get(at + 1)),
            Some(&file.to_string_lossy().into_owned())
        );
        assert!(!args.iter().any(|arg| arg == "--append-system-prompt"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every agent is told how to find another desktop session and a pull request's owner, and to reach it by id,
    /// through the CLI.
    #[test]
    fn every_agent_is_told_how_to_reach_another_session() {
        let text = instructions();
        for command in [
            "`$NEXUS_SESSION_ID`",
            "nexus sessions list --json",
            "nexus sessions list --pr <url>",
            "nexus sessions send <id>",
        ] {
            assert!(text.contains(command), "the instructions lack `{command}`");
        }
    }

    /// Every agent whose prompt the workbench builds, with or without the subsession tools, is told how to start an
    /// independent session, hand work over without replacing its own, and get the result. Agents that take their
    /// servers in the session get the same words. Archiving is not here: such an agent may have no tool for it.
    #[test]
    fn every_agent_is_told_how_to_start_an_independent_session_and_get_its_result() {
        for phrase in [
            "Use start_session for coordinated work, even if the person says \"new session\", and in another trusted \
             project.",
            "If it refuses the project, tell the person why and wait.",
            "Without start_session, or for a session the person owns, run `nexus sessions start \"<prompt>\" --project",
            "Before a hand-over, first commit your work on its branch",
            "ask for a report to `$NEXUS_SESSION_ID`",
            "`nexus sessions wait <id>`",
        ] {
            assert!(SESSIONS_GUIDANCE.contains(phrase), "SESSIONS_GUIDANCE lacks: {phrase}");
        }
        for word in ["archive", "remember"] {
            assert!(!SESSIONS_GUIDANCE.contains(word), "SESSIONS_GUIDANCE names {word}");
        }
        for text in [instructions(), session_tool_instructions()] {
            assert!(text.contains(SESSIONS_GUIDANCE));
        }
        // It is in many agents' prompts: keep it short. The finding sentences (id, list --json, --pr) cost about 30 words.
        let words = SESSIONS_GUIDANCE.split_whitespace().count();
        assert!(words <= 130, "SESSIONS_GUIDANCE holds {words} words");
    }

    /// Every prompt the workbench builds tells the agent to answer questions about Nexus from its docs, with the docs
    /// tools the built-in server lists, qualified for an agent that needs the server's name.
    #[test]
    fn every_agent_is_told_to_answer_about_nexus_from_its_docs() {
        for text in [instructions(), session_tool_instructions()] {
            assert!(text.contains(SELF_KNOWLEDGE_GUIDANCE));
        }
        for name in nexus_client::mcp_catalog::DOCS_TOOL_NAMES {
            assert!(SELF_KNOWLEDGE_GUIDANCE.contains(&format!("`{name}`")), "{name}");
        }
        let qualified = session_tool_instructions_with(ToolNames::ServerQualified);
        assert!(qualified.contains("`nexus__search_nexus_docs`") && qualified.contains("`nexus__read_nexus_docs`"));
        assert!(!SELF_KNOWLEDGE_GUIDANCE.contains('\u{2014}'), "no em dash");
    }

    #[test]
    fn instructions_file_is_named_by_its_content_and_rewritten_when_wrong() {
        let dir = std::env::temp_dir().join(format!("wb-instructions-{}", uuid::Uuid::new_v4().simple()));
        let first = instructions_file(&dir).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(instructions_file(&dir).ok().as_ref(), Some(&first));
        // A file cut short (or changed) under the same name is put right, never passed on.
        std::fs::write(&first, "truncated").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(instructions_file(&dir).ok().as_ref(), Some(&first));
        assert_eq!(std::fs::read_to_string(&first).ok(), Some(instructions()));
        // Nothing staged is left behind.
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{e}"))
            .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Windows can't start a batch file (`claude.cmd`, `codex.cmd`: npm installs) with a line break in an argument
    /// (CVE-2024-24576), so no argument the workbench gives an agent may hold one: every agent, fresh or resumed, a fork,
    /// a rewind, with the app's tools added.
    #[test]
    fn no_launch_argument_has_a_line_break() {
        let dir = std::env::temp_dir().join(format!("wb-instructions-{}", uuid::Uuid::new_v4().simple()));
        let file = instructions_file(&dir).unwrap_or_else(|e| panic!("{e}"));
        for agent in SessionAgent::ALL {
            for (resume, fork, rewind) in [(false, false, None), (true, false, Some("m1")), (true, true, None)] {
                let start = Start {
                    mode: PermissionMode::AcceptEdits,
                    model: Some("claude-sonnet-4-5"),
                    effort: Some(Effort::High),
                    fast: false,
                    native_id: "11111111-2222-3333-4444-555555555555",
                    resume,
                    fork,
                    cwd: "/work/repo",
                    rewind,
                    rewind_required: false,
                    on_subscription: false,
                    instructions: Some(&file),
                    prompt: None,
                    name: Some("orchestrator"),
                };
                let mut spawn = crate::process::Spawn {
                    program: std::path::PathBuf::from(format!("C:\\npm\\{}.cmd", agent.as_str())),
                    args: args(agent, &start, false, None),
                    env: Default::default(),
                    cwd: std::path::PathBuf::from("/work/repo"),
                };
                let mut grant = crate::orchestra::Grant::new();
                grant.toolsets.terminal = true;
                crate::orchestra::inject(&mut spawn, agent, &grant, 4123);
                for arg in &spawn.args {
                    assert!(!arg.contains(['\r', '\n']), "{agent:?} gets a line break in {arg:?}");
                }
                assert_eq!(crate::process::batch_line_break(&spawn), None);
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn capabilities_by_version() {
        let claude = capabilities(SessionAgent::Claude, Some("2.1.292")).unwrap_or_else(|| panic!("no controls"));
        assert_eq!(claude.version.as_deref(), Some("2.1.292"));
        assert_eq!(claude.stop, ["agent", "shell"]);
        assert_eq!(claude.background, ["shell"]);
        assert_eq!(claude.output, ["shell"]);
        assert!(claude.message.is_empty());
        assert_eq!(claude.interrupt_spares_agents, crate::claude::PER_TASK_STOP);
        assert!(capabilities(SessionAgent::Claude, Some("2.2.0")).is_some());
        let codex = capabilities(SessionAgent::Codex, Some("0.164.0")).unwrap_or_else(|| panic!("no controls"));
        assert_eq!(codex.stop, ["agent"]);
        assert!(codex.background.is_empty() && codex.output.is_empty());
        assert!(!codex.interrupt_spares_agents);
        assert!(capabilities(SessionAgent::Codex, Some("0.165.0-alpha.2")).is_some());
        for (agent, version) in [
            (SessionAgent::Claude, Some("2.1.291")),
            (SessionAgent::Claude, Some("2.1")),
            (SessionAgent::Claude, Some("latest")),
            (SessionAgent::Claude, None),
            (SessionAgent::Codex, Some("0.163.9")),
            (SessionAgent::Codex, Some("")),
        ] {
            assert_eq!(capabilities(agent, version), None, "{agent:?} {version:?}");
        }
    }
}
