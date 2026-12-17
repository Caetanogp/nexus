//! A subsession's card in its parent's transcript (board P2 of the subsessions page): one card per subsession, drawn
//! where the parent's agent started it, in place of the `start_session` call's row, and updated in place as the child
//! runs, needs the person and ends. Its head is the canon's sub-agent row (Canon · Session transcript, board
//! "Transcript: sub-agents, plan and tasks": state mark, name, the agent's logo and model, time); under it the branch
//! and what it changed, what the child does now or asks, or how it ended; then its actions. The child's approval is
//! answered in the card, as the canon's row that "opens in place with its question".
//!
//! The rules (state, lines, actions) are `rules.rs`'s. Every action goes through one place,
//! `Workspace::subsession_card_action` (`session_message.rs`). The results that come back update the cards, so the
//! transcript shows no separate "Received results from subsessions" fold for them, and the rows of waiting on and
//! messaging a subsession give way to its card (`sessions::code_folds::said_by_card`).
//!
//! What a live child does now and what it asks are read from its own log while its card is on screen (the app's `poll`), with
//! the same fold the Agents tab reads a session with (`nexus_workbench::crew_fold`).
//!
//! This module holds the cards' state (`Cards`), what a card shows (`Card`), the rules (`rules.rs`) and how a block
//! lays out (`block.rs`). The app's `workspace/subsession_card.rs` reads the children's logs, answers, and draws.

pub mod block;
pub mod rules;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nexus_desktop_sessions::code::{Block, CloudStart, Todo, cloud_start};
use nexus_workbench::crew_fold::CrewFolder;
use nexus_workbench::event::{Sender, SessionAgent, StoredEvent, WbEvent};
use nexus_workbench::session_results::{ReadResult, session_results};
use rules::{CardState, Changes, SubsessionCardAction};

/// How often a live child's log is read while its card shows and a window has the focus.
pub const LIVE_READ: Duration = Duration::from_secs(2);

/// The subsessions an open session started, as its transcript holds them, and what each live one does now.
#[derive(Default)]
pub struct Cards {
    /// Each subsession's card: the block of the first `start_session` call that started it.
    pub starts: HashMap<String, usize>,
    /// The latest result each subsession sent back, as the transcript holds it.
    pub results: HashMap<String, ReadResult>,
    result_deliveries: HashMap<String, i64>,
    /// What each child read from its log does now and asks.
    pub live: HashMap<String, Live>,
    /// The approvals being answered from a card, by request id: their buttons wait.
    pub answering: HashSet<String>,
    /// Each card's look as last drawn: a card that changes is measured again.
    pub drawn: HashMap<String, Look>,
    pub reading: bool,
    /// When the next read of the live children is due.
    pub next: Option<Instant>,
    /// The task each subsession was started with, from its `start_session` call: its block's task card quotes it.
    pub prompts: HashMap<String, String>,
    /// The blocks the person opened or folded, and when: the rest stay folded to their head row.
    pub folds: HashMap<String, Fold>,
    /// The blocks whose task card shows the whole prompt ("Show more").
    pub prompts_open: HashSet<String>,
    /// The subsessions Gateway started in the cloud (`code::cloud_start`).
    pub cloud: HashSet<String>,
}

/// A block the person opened or folded.
#[derive(Clone, Copy)]
pub struct Fold {
    pub open: bool,
    /// When: a block opened just now fades its body in (`view.rs`).
    pub at: Instant,
    /// Counts the person's toggles, so each opening plays its fade again.
    pub turn: u64,
}

impl Fold {
    /// Whether the entrance animation may still start.
    pub fn opened_recently(self) -> bool {
        self.open && self.at.elapsed() < OPENED_WINDOW
    }
}

/// A child's log as read so far: folded, the session rule each of its requests offers, its plan and its last words.
pub struct ChildLog {
    pub folder: CrewFolder,
    /// By request id: the suggestion "Allow for this session" keeps (`permission_queue::session_suggestion`).
    pub for_session: HashMap<String, usize>,
    /// Its plan as it last wrote it (TodoWrite); a rewind clears it.
    pub todos: Vec<Todo>,
    /// The last line of its last message (`block::said_line`).
    pub said: Option<String>,
}

impl ChildLog {
    pub fn new(agent: SessionAgent) -> Self {
        Self {
            folder: CrewFolder::new(agent),
            for_session: HashMap::new(),
            todos: Vec::new(),
            said: None,
        }
    }

    pub fn push(&mut self, events: &[StoredEvent]) {
        for stored in events {
            match &stored.event {
                WbEvent::Approval {
                    request_id,
                    suggestions,
                    ..
                } => {
                    if let Some(index) = nexus_desktop_models::permission_rules::session_suggestion(suggestions) {
                        self.for_session.insert(request_id.clone(), index);
                    }
                }
                WbEvent::Tool {
                    name,
                    input,
                    parent: None,
                    ..
                } if name == "TodoWrite" => self.todos = nexus_desktop_sessions::code::parse_todos(input),
                WbEvent::Text { text, parent: None, .. } => {
                    if let Some(said) = block::said_line(text) {
                        self.said = Some(said);
                    }
                }
                WbEvent::Rewind { .. } => self.todos.clear(),
                _ => {}
            }
        }
        self.folder.push(events);
    }
}

/// A child's log, folded.
pub struct Live {
    pub log: Arc<Mutex<ChildLog>>,
    /// Its latest action, in one line ("Run cargo test -p checkout").
    pub doing: Option<String>,
    /// Its oldest open approval.
    pub asks: Option<Ask>,
    /// Its plan.
    pub plan: Vec<Todo>,
    /// How many tools it used.
    pub tools: u64,
    /// What it last said.
    pub said: Option<String>,
}

#[derive(Clone)]
pub struct Ask {
    pub request_id: String,
    /// What it asks, in one line (`agents_tool::model::need_line`).
    pub line: String,
    /// A tool's request, answered with Allow, Allow for this session or Deny; not a question or a plan.
    pub inline: bool,
    /// The session rule its agent offers, sent with "Allow for this session"; none, and that answer does not show.
    pub for_session: Option<usize>,
}

/// What decides a card's height: when it changes, its row is measured again.
#[derive(Clone, PartialEq, Eq)]
pub struct Look {
    pub state: CardState,
    pub open: bool,
    pub prompt_open: bool,
    pub step: bool,
    pub said: bool,
    pub tools: bool,
    pub plan: usize,
    pub tests: bool,
    pub branch: bool,
    pub actions: usize,
}

/// How long after the person opens a block its body may still fade in: a frame that draws it late plays it whole.
pub const OPENED_WINDOW: Duration = Duration::from_millis(600);

impl Cards {
    /// Read where each subsession's card is, and the results each one sent, from the blocks just read.
    /// Return the open rows whose results changed so the transcript can measure their new height.
    pub fn index_blocks(&mut self, blocks: &[Block]) -> Vec<usize> {
        self.starts.clear();
        self.cloud.clear();
        self.result_deliveries.clear();
        let old_results = std::mem::take(&mut self.results);
        for (ix, block) in blocks.iter().enumerate() {
            match block.inner() {
                Block::Tool { call, name, .. } => {
                    if let Some(child) = call.output.as_ref().and_then(|output| output.subsession.as_ref()) {
                        self.starts.entry(child.clone()).or_insert(ix);
                        if cloud_start(name, call) == Some(CloudStart::Starting) {
                            self.cloud.insert(child.clone());
                        }
                        if let Some(prompt) = block::prompt_of(&call.input) {
                            self.prompts.entry(child.clone()).or_insert(prompt);
                        }
                    }
                }
                Block::User {
                    seq,
                    text,
                    from: Some(Sender::Session { .. }),
                    rewound: false,
                    ..
                } => {
                    for result in session_results(text).into_iter().flatten() {
                        self.result_deliveries.insert(result.session_id.clone(), *seq);
                        self.results.insert(result.session_id.clone(), result);
                    }
                }
                _ => {}
            }
        }
        self.live.retain(|child, _| self.starts.contains_key(child));
        self.starts
            .iter()
            .filter(|(child, _)| self.is_open(child) && self.results.get(*child) != old_results.get(*child))
            .map(|(_, &row)| row)
            .collect()
    }

    /// Whether subsession `child` has a card in this transcript.
    pub fn has_card(&self, child: &str) -> bool {
        self.starts.contains_key(child)
    }

    /// The latest result each subsession sent back, by session id: the compare card reads its attempts' from here
    /// (`compare_card.rs`).
    pub fn results(&self) -> &HashMap<String, ReadResult> {
        &self.results
    }

    pub fn result_delivery(&self, child: &str) -> Option<i64> {
        self.result_deliveries.get(child).copied()
    }

    /// The open approval of `child` its card answers.
    pub fn ask(&self, child: &str) -> Option<&Ask> {
        self.live.get(child)?.asks.as_ref()
    }

    /// Whether `child`'s block is open. Every block begins folded to its head row; only the person opens it.
    pub fn is_open(&self, child: &str) -> bool {
        self.open_fold(child).is_some()
    }

    /// Open `child`'s block if it is folded, or fold it.
    pub fn toggle(&mut self, child: &str) {
        let open = !self.is_open(child);
        let turn = self.folds.get(child).map_or(0, |fold| fold.turn + 1);
        self.folds.insert(
            child.to_string(),
            Fold {
                open,
                at: Instant::now(),
                turn,
            },
        );
    }

    /// The current opening, so its body can keep its identity after the entrance animation ends.
    pub fn open_fold(&self, child: &str) -> Option<Fold> {
        self.folds.get(child).copied().filter(|fold| fold.open)
    }

    /// Show the whole prompt on `child`'s task card, or one line again.
    pub fn toggle_prompt(&mut self, child: &str) {
        if !self.prompts_open.remove(child) {
            self.prompts_open.insert(child.to_string());
        }
    }
}

/// Everything one card shows, read from the child's session, its results and its log.
pub struct Card {
    pub title: String,
    pub agent: Option<SessionAgent>,
    pub model: Option<String>,
    pub state: CardState,
    /// The head leads with the cloud mark in place of the state mark (`rules::cloud_mark`).
    pub cloud: bool,
    /// The shimmering words at the head's right end: "Starting in the cloud" (`rules::head_note`).
    pub note: Option<&'static str>,
    pub step: Option<String>,
    pub time: Option<String>,
    pub branch: Option<String>,
    pub changes: Option<Changes>,
    pub tests: Option<String>,
    pub actions: Vec<SubsessionCardAction>,
    /// Its approval is being answered.
    pub answering: bool,
    /// The person's current opening. Every block begins folded.
    pub open: Option<Fold>,
    /// It finished just now: its result fades in.
    pub finished_now: bool,
    /// The task the parent started it with, and whether its card shows all of it.
    pub prompt: Option<String>,
    pub prompt_open: bool,
    /// Its plan, how many tools it used ("Used 8 tools") and what it last said: while it runs.
    pub plan: Vec<Todo>,
    pub tools: Option<String>,
    pub said: Option<String>,
}

/// How long after a child finished its result may still fade in.
pub const FINISHED_WINDOW: i64 = 600;
