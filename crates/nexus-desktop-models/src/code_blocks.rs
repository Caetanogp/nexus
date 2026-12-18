//! What a Code session's transcript shows, as read from its events: one [`Block`] per row, with the tool calls, the
//! plan's steps and the images a tool returned. The app's `code.rs` reads the events into these; views draw them.

use std::sync::Arc;

use gpui_kit::Image;
use nexus_workbench::event::{Decision, PermissionSuggestion, SessionAgent, TurnStatus};
use serde_json::Value;

use crate::subagent_rows::{AgentEnd, AgentRow};
use crate::voice_summary::VoiceSummary;

/// One thing the transcript shows, made from the session's events.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Setup(Box<nexus_workbench::setup_timeline::SetupRow>),
    /// What the person sent. `seq` is its event; `from`: a linked session wrote it, not the person; `rewound`: a
    /// later rewind or revert took it back (`revert.ts`'s `isReverted`), so it shows dimmed and cannot be rewound to.
    /// `at`: when it was sent (ms since 1970). `images`: how many images went with it.
    User {
        seq: i64,
        at: i64,
        text: String,
        from: Option<nexus_workbench::event::Sender>,
        rewound: bool,
        images: usize,
        image_data: Vec<nexus_workbench::event::Image>,
    },
    /// A turn's end (`timeline.ts`'s `turn` item): its line, and "Restore to here" (`revert-turn.tsx`). `seq` is the
    /// `turnEnd` event, the point a revert goes back to. `tokens`, `cost_usd` and `model` add up its `usage` events
    /// (the session's own agent names the model). `reverted`: a later revert undid it. `at`: when the turn ended (ms
    /// since 1970), the answer's time.
    Turn {
        seq: i64,
        at: i64,
        status: TurnStatus,
        duration_ms: u64,
        cost_usd: Option<f64>,
        tokens: u64,
        model: Option<String>,
        /// The agent at this turn, when the transcript has switch events.
        agent: Option<SessionAgent>,
        reverted: bool,
    },
    Text(String),
    /// The agent's thinking, and how long it took when the log says (from the event before it to its own).
    Thinking(String, Option<u64>),
    Tool {
        /// The tool call: a stable key when sub-agent steps move this row.
        call_id: String,
        name: String,
        summary: String,
        /// What a failed call said (its result's text, trimmed); None while it has not failed.
        error: Option<String>,
        /// A file tool's call (its event) and the file it names: what Changes follows (`follow_edits.rs`).
        edit: Option<(i64, String)>,
        /// The images its result returned (a screenshot), shown under its row (`tool-images.tsx`).
        images: Vec<ToolImage>,
        /// What the call took and gave back, for its opened row (`ToolBody`) and "Move to background".
        call: Box<ToolCall>,
    },
    /// An error: a turn's (`WbEvent::TurnEnd`'s `error`) or one the session recorded (`WbEvent::Error`), such as an
    /// agent that could not start. The second field is what the agent printed (its last stderr lines), shown under it.
    Error(String, Option<String>),
    /// An event Gateway's history did not keep (over its per-event cap): its place, with a placeholder.
    Omitted,
    /// A notice the session recorded (`WbEvent::Notice`): Claude Code compacted the conversation, the agent restarted,
    /// and the like. It shows as a divider at its place, so the person sees where the conversation changed.
    Notice(String),
    /// A watched command ended (a `Notice` of kind `watch`): drawn as its step, not as the sentence the agent got.
    Watched(Box<nexus_workbench::event::WatchNotice>),
    /// A notice the window draws by its kind, not as its line: commands left running and a silent watched command as
    /// their steps, a project nobody trusted yet with its answer. `text`: the line, for a surface that draws only that.
    KindedNotice {
        text: String,
        kind: Box<nexus_workbench::event::NoticeKind>,
    },
    /// The session runs on another plan account from this turn: the account's id (None: the agent's own login, or the
    /// account every cloud machine gets), and its email when the log says it. The window names it and draws it as a
    /// notice.
    AccountMove {
        account: Option<String>,
        name: Option<String>,
    },
    /// A voice call held in the session ended (`WbEvent::VoiceCall`): the end-of-call card the Assistant's thread
    /// shows too (`voice::summary_card`).
    Voice(Box<VoiceSummary>),
    /// A sub-agent: a Task or Agent call (`tool-view.tsx`'s `AgentRow`). What it did follows it as [`Block::Inside`]
    /// blocks, then its [`Block::AgentEnd`]; they show while its row is open.
    Agent(Box<AgentRow>),
    /// The end of a sub-agent's open body (`work-run.tsx`'s `AgentBody`): "Starting…" or "No steps recorded." when it
    /// did nothing yet, what it is writing, and its result once it ended. Always inside its own call.
    AgentEnd(Box<AgentEnd>),
    /// A block a sub-agent made, under the call that started it (`timeline.ts`'s `place`). `path`: the sub-agent calls
    /// above it, outermost first; it shows when each of their rows is open.
    Inside {
        path: Vec<String>,
        block: Box<Block>,
    },
    /// A Nexus page the session published (`page_links.rs`), as a card after the call or the answer that named it,
    /// once per turn: a later write of the same page in the turn updates the first card (`pagesWritten`). `turn` is the
    /// turn's `turnStart` event (0 when it is not read); `seq` the event that last wrote the page; `written`: a call
    /// wrote it (a page tool's answer, or the CLI's `View it:` line), so the side pane opens it on its own
    /// (`workspace/code_pages.rs`). A page an answer only links to shows its card and opens nothing.
    Page {
        page_id: String,
        title: Option<String>,
        turn: i64,
        seq: i64,
        written: bool,
    },
    /// The agent asked to use a tool; `answer` is None until the person (or the agent's stop) answered.
    Approval {
        request_id: String,
        tool: String,
        summary: String,
        description: Option<String>,
        /// What the tool is given: a question's questions, a plan's Markdown.
        input: Value,
        /// The rules the agent offers to allow calls like it from now on ("Always allow" sends one by its index).
        suggestions: Vec<PermissionSuggestion>,
        answer: Option<Decision>,
        /// Denied because the plan went to a new session (the app's `code::MOVED_ON`), not because the person refused it.
        moved: bool,
        /// What the answer said: a question's receipt (`questionReceipt`).
        message: Option<String>,
    },
    /// A message the person sent while the agent worked, waiting behind its turn (`queued.ts`). `seq` is its `User`
    /// event. The dock shows it as a chip, not the transcript; these come last, in the order they wait.
    Queued {
        seq: i64,
        text: String,
    },
    /// The agent's plan (its latest TodoWrite; Codex's plan comes as one too), when it shows above the composer
    /// (`timeline.ts` `planVisible`). The dock shows it, not the transcript; it comes last.
    Plan(Vec<Todo>),
    /// Another session's message in this session's agent inbox, with its state (`inbox_message.rs`). It never shows
    /// as the person's message and never waits in the dock. A waiting one comes last, pinned; a delivered one sits at
    /// the `User` row that carried it, which draws nothing itself.
    Inbox(Box<crate::inbox_message::InboxMessage>),
}

impl Block {
    /// The block itself, out of its sub-agent's [`Block::Inside`].
    pub fn inner(&self) -> &Block {
        match self {
            Block::Inside { block, .. } => block.inner(),
            block => block,
        }
    }

    /// The sub-agent calls above it, outermost first; empty at the top.
    pub fn path(&self) -> &[String] {
        match self {
            Block::Inside { path, .. } => path,
            _ => &[],
        }
    }
}

/// A tool call as the agent made it: its id, its input, and its result once in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolCall {
    pub id: String,
    pub input: Value,
    pub output: Option<ToolOutput>,
}

/// A call's result: its text (the core caps it at 64 KiB), and whether it failed or was cut.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolOutput {
    pub handoff: Option<HandedOff>,
    /// The subsession a `start_session` call started, by its session id: the transcript draws its card in place of
    /// the call's row (`workspace/subsession_card.rs`).
    pub subsession: Option<String>,
    pub text: String,
    pub error: bool,
    pub truncated: bool,
}

/// The successor named in a completed Nexus handoff tool result.
#[derive(Debug, Clone, PartialEq)]
pub struct HandedOff {
    pub session_id: String,
    pub title: String,
    pub agent: SessionAgent,
}

impl HandedOff {
    /// The successor a handoff tool's answer `text` names; None for another tool, a failed call or another answer.
    pub fn parse(tool: &str, text: &str, failed: bool) -> Option<Self> {
        if failed || !matches!(tool, "handoff_session" | "mcp__nexus_app__handoff_session") {
            return None;
        }
        let answer: Value = serde_json::from_str(text).ok()?;
        Some(Self {
            session_id: answer.get("session_id")?.as_str()?.to_owned(),
            title: answer.get("title")?.as_str()?.to_owned(),
            agent: SessionAgent::parse(answer.get("agent")?.as_str()?)?,
        })
    }
}

/// One step of the agent's plan.
#[derive(Debug, Clone, PartialEq)]
pub struct Todo {
    pub content: String,
    pub status: TodoStatus,
    /// What the agent says while it does the step ("Running the tests"); Codex gives none.
    pub active_form: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

/// An image a tool returned, decoded once as the transcript is read.
#[derive(Clone)]
pub struct ToolImage {
    pub name: String,
    pub media_type: &'static str,
    pub image: Arc<Image>,
}

impl PartialEq for ToolImage {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.media_type == other.media_type && self.image.id() == other.image.id()
    }
}

impl std::fmt::Debug for ToolImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolImage")
            .field("name", &self.name)
            .field("media_type", &self.media_type)
            .field("bytes", &self.image.bytes.len())
            .finish()
    }
}

impl ToolImage {
    /// The image as the full-size viewer takes it (`image_viewer.rs`).
    pub fn attachment(&self) -> nexus_desktop_services::attachments::Attachment {
        nexus_desktop_services::attachments::image_attachment(
            self.name.clone(),
            self.media_type,
            Arc::new(self.image.bytes.clone()),
        )
    }
}
