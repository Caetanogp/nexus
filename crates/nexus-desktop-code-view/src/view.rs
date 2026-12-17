//! The open Code session's state: its transcript as last read, the list that lays it out, and what the person opened,
//! hovered or picked in it. The app makes it (`workspace/code_view.rs`, `new_code_view`) and draws it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Instant;

use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use nexus_desktop_sessions::code::{Block, Transcript};
use nexus_desktop_sessions::code_folds::{self, changed_indices, fold_keys, layout};
use nexus_desktop_sessions::transcript_reading::{AgentAt, agents_at, older_blocks, place_in_focus};
use nexus_desktop_sessions::transcript_sync as sync;
use nexus_desktop_ui::find_bar::mark_colors;
use nexus_desktop_ui::short_links::short_links;

use crate::action_card::ActionCard;
use crate::answer_files::AnswerFiles;
use crate::auto_browser::AutoBrowser;
use crate::auto_page::AutoPage;
use crate::cite::CiteState;
use crate::dock::Dock;
use crate::find::{FindMatch, Part, place_of};
use crate::start_card::StartCard;
use crate::state::{Editing, Pending, Restoring, Rewinding};

/// How far past the visible part the transcript lays out blocks, so a scroll does not show them pop in.
const OVERDRAW: Pixels = px(800.);

/// The open Code session.
pub struct CodeView {
    pub id: String,
    /// This session's `/compact` state (`compaction.rs`).
    pub compaction: nexus_desktop_setup::compaction::State,
    pub start_card: crate::start_card::StartCard,
    pub action_card: crate::action_card::ActionCard,
    pub blocks: Vec<Block>,
    /// The event each block starts at (`code::Transcript::starts`).
    pub starts: Vec<i64>,
    pub setup_scrolls: std::collections::HashMap<String, ScrollHandle>,
    pub queue: nexus_workbench::queued_delivery::Queue,
    /// When the agent read each message (`code::Transcript::reads`).
    pub reads: std::collections::BTreeMap<i64, i64>,
    pub cite: crate::cite::CiteState,
    pub context_estimate: nexus_workbench::context_breakdown::Estimate,
    /// A message search hit to show once the transcript holds it (`code_jump.rs`).
    pub jump: Option<crate::jump::Jump>,
    /// A Markdown view for each `Text` block, by the block's index; kept while the text is unchanged.
    pub texts: Vec<Option<Entity<TextViewState>>>,
    /// The last event read, to read the transcript again only when it moved.
    pub last_seq: i64,
    /// The first event shown: the transcript reads from it to the end, so new events never move the blocks above.
    /// It belongs to this view: opening a session builds a new view (`Workspace::open_code`), which starts from the
    /// latest page ([`crate::code::EVENTS`] events). The older pages read before are dropped, with the minimap's drag.
    pub start: Option<i64>,
    /// Older events exist before `start`.
    pub more: bool,
    /// The reader scrolled near the top: the next read takes the page before `start` too.
    pub older: bool,
    /// The `start` the page before was last asked for. A server's page lands after its read, so this asks once.
    pub asked_before: Option<i64>,
    pub loaded: bool,
    pub navigation_fresh: bool,
    /// Dropping the view cancels the callback of its background transcript read.
    pub reading: Option<Task<()>>,
    /// A change arrived during the read: read once more after it completes.
    pub read_again: bool,
    pub commands: Option<Vec<String>>,
    pub error: Option<SharedString>,
    /// What the dock under the session keeps: its text fields, a question's picks, the open menu.
    pub dock: Dock,
    /// Set while the session is being made, until its first events are read.
    pub pending: Option<Pending>,
    /// Since when the agent works (or the session starts), for the working line's elapsed time.
    pub working_since: Option<Instant>,
    /// The transcript as a list that lays out only the blocks on screen: one item per block, then the tail (the
    /// draft, the working line, a note). A long session drew every block on each frame, the caret's blink included.
    /// It follows the end while the end shows.
    pub list: ListState,
    /// The message just copied (its event), whose Copy shows a check for a moment.
    pub copied: Option<i64>,
    /// The turn a fork is being made from: its Fork waits, so a second click makes no second fork.
    pub forking: Option<i64>,
    /// The message under the pointer, the person's or a linked session's: its actions show.
    pub hovered_message: Option<i64>,
    /// The row of a batch of subsession results under the pointer (the message's seq, the child): its Open fades in.
    pub hovered_result: Option<(i64, usize)>,
    /// The row under the pointer and the turn it belongs to: a turn's footer actions show while any row of its answer
    /// is hovered, not only the footer.
    pub hovered_turn: Option<(usize, i64)>,
    /// Each hover footer's fade: a message's by its seq, a turn's by `-seq - 1`, as `copied` keys them.
    pub message_actions: RefCell<HashMap<i64, nexus_desktop_composer::message_actions::Motion>>,
    pub copied_reset: Option<Task<()>>,
    /// The message the person asked to rewind to; its confirmation shows under it.
    pub rewinding: Option<Rewinding>,
    /// The message being edited in place.
    pub editing: Option<Editing>,
    /// The turn "Restore to here" was asked on.
    pub restoring: Option<Restoring>,
    pub agent_switch: Option<crate::agent_switch::PendingSwitch>,
    /// Failed tool rows opened to show their error, by call.
    pub open_errors: HashSet<String>,
    /// Rows of several commands left running the person opened (`leftover_row.rs`), by the first command's id.
    pub open_leftovers: HashSet<String>,
    /// Sub-agent rows the person opened (true) or folded (false), by call. The rest start collapsed.
    pub open_agents: HashMap<String, bool>,
    /// The sub-agent whose own view shows (`agent_view.rs`), by call: the transcript draws only its part.
    pub focus: Option<String>,
    /// Each sub-agent in the blocks, by call: where its row and its end are, and whether it runs.
    pub agents: HashMap<String, AgentAt>,
    /// What each running sub-agent is still writing (`stream.rs`), by call: drawn at the end of its open body.
    pub agent_drafts: Vec<(String, String)>,
    /// Tool rows opened to what they did (`tool_body.rs`), by call.
    pub open_tools: HashSet<String>,
    /// The tool row under the pointer, by call: its chevron fades in (`tool_body.rs`).
    pub hovered_tool: Option<String>,
    /// Opened rows showing their whole output ("Show all N lines").
    pub all_output: HashSet<String>,
    /// Folded diffs the person opened with "Show diff" (`diff_fold.rs`), by `diff_fold::fold_key`.
    pub shown_diffs: HashSet<String>,
    /// Commands being moved to the background, by call id.
    pub moving: HashSet<String>,
    /// The last row action that failed (Move to background, open in the editor): its call id and why.
    pub row_error: Option<(String, String)>,
    /// The answer the agent is still writing (`stream.rs`), drawn after the transcript until its text event lands.
    pub streamed: Option<(String, Entity<TextViewState>)>,
    /// Opens the pages the session writes, as it writes them (`code_pages.rs`).
    pub auto_page: AutoPage,
    /// The files of each ended turn, for the row of links at the top of its answer (`answer_links.rs`).
    pub answer_files: AnswerFiles,
    /// The Browser that opens on its own when the agent starts a server (`auto_preview.rs`).
    pub auto_browser: crate::auto_browser::AutoBrowser,
    /// The minimap's hover and drag (`minimap.rs`): a drag ends with the session it scrolls.
    pub minimap: nexus_desktop_ui::minimap::MinimapState,
    /// How many blocks older pages put above the ones first shown: what keeps find's match in place.
    pub shifted: usize,
    /// Find in this session (`code_find.rs`).
    pub find: crate::find::CodeFind,
    /// The images and videos its answers link to, by path, once asked for (`code_media.rs`).
    pub media: std::collections::HashMap<String, nexus_desktop_sessions::code_media::Media>,
    /// Sent images keep their handles while GPUI loads and draws them.
    pub user_images: crate::sent_images::SentImages,
    /// How each block draws in its run of work (`code_folds.rs`), laid out again as the blocks or the folds change.
    pub folds: Vec<nexus_desktop_sessions::code_folds::Place>,
    /// The cards and folds the person opened (true) or closed (false), by key (`code_folds::Head::key`).
    pub fold_open: std::collections::HashMap<nexus_desktop_sessions::code_folds::Key, bool>,
    /// The cards whose earlier steps the person asked to see.
    pub fold_all: HashSet<i64>,
    /// The rows a card or fold just showed or hid (`code_folds::Moving`).
    pub fold_moving: nexus_desktop_sessions::code_folds::Moving,
    /// The thoughts opened to their text, by event seq.
    pub thoughts_open: HashSet<i64>,
    /// The linked sessions' messages the person turned from how they start (`session_message.rs`): by the message's
    /// event, and `Some(n)` for its batch's child `n`.
    pub messages_turned: HashSet<(i64, Option<usize>)>,
    pub result_bodies: crate::result_bodies::Bodies,
    /// What the turn still running has cost so far: the working line's "$0.84 so far".
    pub turn_cost: Option<f64>,
    /// How long the session's prompt cache stays warm: the meter's "Cache warm · 4:12 left" (`code_meter.rs`).
    pub cache: nexus_workbench::prompt_cache::CacheClock,
    /// A turn ended interrupted since the person's last message, and what its crew still runs (`interrupt_bars.rs`).
    pub interrupted: bool,
    pub crew: nexus_workbench::crew_fold::CrewCounts,
    /// The last event read when Continue was clicked: the Continue row hides until the transcript moves on.
    pub continued_at: Option<i64>,
    /// Up and Down's walk through the messages sent in this session (`prompt_history.rs`).
    pub recall: Option<nexus_desktop_models::prompt_history::Walk>,
    /// The edited messages' versions and which one shows (`message_versions.rs`): ‹ 2 / 2 › on the message.
    pub versions: nexus_desktop_composer::message_versions::Versions,
    /// A move by the session keys waiting on an older page (`code_nav.rs`).
    pub nav: crate::nav::CodeNav,
    /// The blocks that arrived while the reader was scrolled up (`code_scrollback.rs`): "N new" on the jump button.
    pub scrollback: crate::scrollback::Scrollback,
    /// The cards of the subsessions this session started: where each one's card is, its results, and what each live
    /// one does now (`subsession_card.rs`).
    pub subsessions: crate::subsession_card::Cards,
}

impl CodeView {
    /// A view of session `id`, with the parts the window makes: the transcript's list (its scroll handler set), the
    /// start and action cards, the cite state and the dock.
    pub fn new(
        id: String,
        list: ListState,
        start_card: StartCard,
        action_card: ActionCard,
        cite: CiteState,
        dock: Dock,
    ) -> CodeView {
        CodeView {
            id,
            compaction: Default::default(),
            start_card,
            action_card,
            blocks: Vec::new(),
            texts: Vec::new(),
            starts: Vec::new(),
            setup_scrolls: Default::default(),
            queue: Default::default(),
            reads: Default::default(),
            cite,
            context_estimate: Default::default(),
            jump: None,
            last_seq: -1,
            start: None,
            more: false,
            older: false,
            asked_before: None,
            loaded: false,
            navigation_fresh: false,
            reading: None,
            read_again: false,
            commands: None,
            error: None,
            dock,
            pending: None,
            working_since: None,
            list,
            copied: None,
            forking: None,
            hovered_message: None,
            hovered_result: None,
            hovered_turn: None,
            message_actions: Default::default(),
            copied_reset: None,
            rewinding: None,
            editing: None,
            restoring: None,
            agent_switch: None,
            open_errors: HashSet::new(),
            open_leftovers: HashSet::new(),
            open_agents: HashMap::new(),
            focus: None,
            agents: HashMap::new(),
            agent_drafts: Vec::new(),
            open_tools: HashSet::new(),
            hovered_tool: None,
            all_output: HashSet::new(),
            shown_diffs: HashSet::new(),
            moving: HashSet::new(),
            row_error: None,
            streamed: None,
            auto_page: AutoPage::new(false),
            answer_files: AnswerFiles::default(),
            auto_browser: AutoBrowser::new(false),
            minimap: Default::default(),
            shifted: 0,
            find: Default::default(),
            media: Default::default(),
            user_images: Default::default(),
            folds: Vec::new(),
            fold_open: Default::default(),
            fold_all: HashSet::new(),
            fold_moving: Default::default(),
            thoughts_open: HashSet::new(),
            messages_turned: HashSet::new(),
            result_bodies: Default::default(),
            turn_cost: None,
            cache: Default::default(),
            interrupted: false,
            crew: Default::default(),
            continued_at: None,
            recall: None,
            versions: Default::default(),
            nav: Default::default(),
            scrollback: Default::default(),
            subsessions: Default::default(),
        }
    }

    /// Whether the session is not made yet: its id is a draft's and the store has nothing to read.
    pub fn is_draft(&self) -> bool {
        self.pending.is_some() && self.id.starts_with("draft-")
    }

    /// Take what the agent is still writing (`stream.rs`): None once its text landed. True when it changed.
    pub fn stream(&mut self, text: Option<String>, cx: &mut App) -> bool {
        let changed = self.take_stream(text, cx);
        if changed {
            // The tail holds the streamed answer: it is measured again.
            let tail = self.blocks.len();
            self.list.remeasure_items(tail..tail + 1);
        }
        changed
    }

    fn take_stream(&mut self, text: Option<String>, cx: &mut App) -> bool {
        match (text, &self.streamed) {
            (None, None) => false,
            (None, Some(_)) => {
                self.streamed = None;
                true
            }
            (Some(text), Some((shown, _))) if *shown == text => false,
            (Some(text), Some((_, view))) => {
                view.update(cx, |state, cx| state.set_text(&short_links(&text), cx));
                if let Some((shown, _)) = &mut self.streamed {
                    *shown = text;
                }
                true
            }
            (Some(text), None) => {
                let view = cx.new(|cx| TextViewState::markdown(&short_links(&text), cx));
                self.streamed = Some((text, view));
                true
            }
        }
    }

    /// Take the session's blocks as last read. Text views of blocks that did not change are kept, so a growing
    /// session does not re-lay out its whole history.
    pub fn set(&mut self, read: Transcript, cx: &mut App) {
        let _span = nexus_desktop_services::watchdog::span("CodeView::set");
        let Transcript {
            queue,
            reads,
            context_estimate,
            blocks,
            starts,
            last: last_seq,
            start,
            more,
            turn_cost,
            cache,
            interrupted,
            crew,
            versions,
            ..
        } = read;
        self.setup_scrolls.retain(|id, _| {
            blocks
                .iter()
                .any(|block| matches!(block, Block::Setup(row) if &row.id == id))
        });
        for block in &blocks {
            if let Block::Setup(row) = block {
                let scroll = self.setup_scrolls.entry(row.id.clone()).or_default();
                if row.status == nexus_workbench::event::SetupStatus::Running {
                    scroll.scroll_to_bottom();
                }
            }
        }
        self.queue = queue;
        self.reads = reads;
        self.interrupted = interrupted;
        self.crew = crew;
        self.context_estimate = context_estimate;
        // Snapshot the fold keys that correspond to `self.folds` before prepending any older page.
        let old_fold_keys = code_folds::fold_keys(&self.blocks, &self.starts);
        // And the events the message versions' rows were laid out for.
        let old_starts = self.starts.clone();
        // An older page landed above: its blocks go in before the ones shown. The list moves its anchor past them,
        // which keeps the reader on the block they were reading.
        let earlier = matches!((self.start, start), (Some(shown), Some(read)) if read < shown);
        let above = if earlier {
            older_blocks(&self.blocks, &blocks)
        } else {
            0
        };
        if above > 0 {
            self.texts.splice(0..0, std::iter::repeat_n(None, above));
            self.blocks.splice(0..0, blocks[..above].iter().cloned());
            self.starts.splice(0..0, starts[..above].iter().copied());
            self.list.splice(0..0, above);
            // The previous row 0 carried 28 px top padding; now that blocks sit above it, it drops to 14 px.
            if above < blocks.len() {
                self.list.remeasure_items(above..above + 1);
            }
            self.shifted += above;
        }
        let texts = retain_texts(&self.blocks, &self.starts, &mut self.texts, &blocks, &starts, cx);
        let live_texts: HashSet<EntityId> = texts
            .iter()
            .filter_map(|view| view.as_ref().map(Entity::entity_id))
            .collect();
        self.cite.observers.retain(|id, _| live_texts.contains(id));
        // Plan minimal per-hunk list edits and dirty answer-link rows in one alignment pass so insertions under one
        // running subagent splice at that subagent without disturbing unrelated rows or re-scanning earlier turns.
        let updates = sync::plan_updates(&self.blocks, &self.starts, &blocks, &starts);
        for edit in updates.edits {
            match edit {
                sync::ListEdit::Remeasure(range) => self.list.remeasure_items(range),
                sync::ListEdit::Splice { range, count } => self.list.splice(range, count),
            }
        }
        self.list.remeasure_items(blocks.len()..blocks.len() + 1);
        for row in updates.changed_answer_rows {
            self.list.remeasure_items(row..row + 1);
        }
        self.start = start;
        self.more = more;
        self.dock.permissions.follow(&blocks);
        let pending = self.dock.permissions.current(&blocks);
        self.dock.follow(pending, cx);
        // The session's own first message takes the draft's place.
        if let Some(seq) = blocks.iter().find_map(|block| match block {
            Block::User { seq, from: None, .. } => Some(*seq),
            _ => None,
        }) && let Some(pending) = self.pending.take()
        {
            self.user_images.keep(seq, pending.images);
        }
        // It is on an older page: the session is well past its start.
        if more {
            self.pending = None;
        }
        self.agents = agents_at(&blocks);
        for row in self.subsessions.index_blocks(&blocks) {
            self.list.remeasure_items(row..row + 1);
        }
        self.result_bodies.retain_results(&blocks, &self.subsessions);
        self.blocks = blocks;
        self.starts = starts;
        self.texts = texts;
        self.turn_cost = turn_cost;
        self.cache = cache;
        self.relayout_from(&old_fold_keys);
        self.versions.set_groups(versions);
        self.relayout_versions(&old_starts);
        // What arrived while the reader was scrolled up: "N new" (`code_scrollback.rs`).
        let away = self.loaded && !self.list.is_following_tail();
        self.scrollback.landed(away, self.last_seq, &self.blocks, &self.starts);
        self.last_seq = last_seq;
        self.loaded = true;
        self.error = None;
    }
}

impl CodeView {
    /// Whether sub-agent `call`'s row is open: as the person left it, else collapsed (`AgentRow`'s `open ?? false`).
    pub fn agent_open(&self, call: &str) -> bool {
        self.open_agents.get(call).copied().unwrap_or(false)
    }

    /// Whether `block` shows: every sub-agent row above it is open.
    pub fn shows(&self, block: &Block) -> bool {
        block.path().iter().all(|call| self.agent_open(call))
    }

    /// Whether `block` draws, and at what depth. In a sub-agent's view only its part draws: its own row (the lead's
    /// message to it), what it did, and its end, from depth 0.
    pub fn place_in_view(&self, block: &Block) -> Option<usize> {
        place_in_focus(block, self.focus.as_deref(), |call| self.agent_open(call))
    }

    /// Whether `block` is one agent's words to another in the focused sub-agent's view: its own row (the lead's task),
    /// a later message in its own part (the person never writes there: the lead does), or its end once it reported.
    pub fn focus_edge(&self, block: &Block) -> bool {
        let Some(call) = &self.focus else {
            return false;
        };
        match block.inner() {
            Block::Agent(row) => &row.call_id == call,
            Block::User { from: None, .. } => block.path().last() == Some(call),
            // While it runs, or when it handed nothing back, its end draws as in the conversation.
            Block::AgentEnd(end) => &end.call_id == call && !end.running && end.outcome.is_some(),
            _ => false,
        }
    }

    /// Show only sub-agent `call`'s part of the transcript, or the whole session again (None). Every row is measured
    /// again, and the list goes to the agent's row: its start in its view, its place in the conversation. True when the
    /// focus changed.
    pub fn focus_agent(&mut self, call: Option<String>) -> bool {
        if self.focus == call {
            return false;
        }
        let shown = call.as_ref().or(self.focus.as_ref()).cloned();
        self.focus = call;
        let count = self.list.item_count();
        self.list.splice(0..count, count);
        // An open find counts again, in what shows now.
        if self.find.open {
            crate::find_count::update_matches(self);
        }
        let Some(at) = shown.and_then(|call| self.agents.get(&call)).copied() else {
            return true;
        };
        // A running agent's view follows it as the session does.
        if self.focus.is_some() && at.running {
            self.list.set_follow_mode(FollowMode::Tail);
        } else {
            self.list.scroll_to(ListOffset {
                item_ix: at.row,
                offset_in_item: px(0.),
            });
        }
        true
    }

    /// Opens or folds sub-agent `call`'s row. Its row and everything under it are measured again.
    pub fn toggle_agent(&mut self, call: &str) {
        let open = !self.agent_open(call);
        self.open_agents.insert(call.to_string(), open);
        if let Some(at) = self.agents.get(call) {
            self.list.splice(at.row..at.end + 1, at.end + 1 - at.row);
        }
    }

    /// Take what the running sub-agents are still writing. True when it changed; their ends are measured again.
    pub fn stream_agents(&mut self, drafts: Vec<(String, String)>) -> bool {
        if drafts == self.agent_drafts {
            return false;
        }
        let old = std::mem::replace(&mut self.agent_drafts, drafts);
        let changed: HashSet<&str> = old
            .iter()
            .chain(&self.agent_drafts)
            .filter(|draft| !old.contains(draft) || !self.agent_drafts.contains(draft))
            .map(|(call, _)| call.as_str())
            .collect();
        for call in changed {
            if let Some(at) = self.agents.get(call) {
                self.list.remeasure_items(at.end..at.end + 1);
            }
        }
        true
    }

    /// Lay the message versions' rows out again after the blocks moved from `old_starts`, or the version shown
    /// changed: the rows whose look changed are measured again.
    pub fn relayout_versions(&mut self, old_starts: &[i64]) {
        let old = self.versions.relayout(&self.blocks);
        for run in
            nexus_desktop_composer::message_versions::changed(old_starts, &old, &self.starts, self.versions.rows())
        {
            self.list.remeasure_items(run);
        }
    }

    /// Show version `seq` of the message whose first version is `key`, or its latest (None), and scroll to it.
    pub fn show_version(&mut self, key: i64, seq: Option<i64>) {
        match seq {
            Some(seq) => self.versions.show(key, seq),
            None => self.versions.back(key),
        }
        let starts = self.starts.clone();
        self.relayout_versions(&starts);
        if let Some(row) = self.versions.shown_row(key) {
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
    }

    /// What sub-agent `call` is still writing.
    pub fn agent_draft(&self, call: &str) -> Option<&str> {
        self.agent_drafts
            .iter()
            .find(|(of, _)| of == call)
            .map(|(_, text)| text.as_str())
    }
}

impl CodeView {
    /// Lay the runs out again, and have the list measure the blocks whose place changed.
    pub fn relayout(&mut self) {
        let old_keys = fold_keys(&self.blocks, &self.starts);
        self.relayout_from(&old_keys);
    }

    /// Lay the runs out again after `self.blocks` and `self.starts` changed from `old_keys`.
    pub fn relayout_from(&mut self, old_keys: &[Option<i64>]) {
        let places = layout(&self.blocks, &self.starts, &self.fold_open, &self.fold_all);
        let new_keys = fold_keys(&self.blocks, &self.starts);
        self.fold_moving.note(old_keys, &self.folds, &new_keys, &places);
        for ix in changed_indices(old_keys, &self.folds, &new_keys, &places) {
            self.list.remeasure_items(ix..ix + 1);
        }
        self.folds = places;
    }

    /// Block `key`'s rail depth while its card or fold eases it in or out; `None` at rest.
    pub fn fold_motion(&self, key: i64) -> Option<u8> {
        self.fold_moving.depth(key)
    }
}

impl CodeView {
    /// Show `found`: open what hides it, close what find opened for the match before, and scroll to it.
    pub fn show_match(&mut self, found: FindMatch) {
        self.reveal_match(found);
        self.find.show(found, self.shifted);
    }

    /// The marks in your message at block `ix`, as its text draws them.
    pub fn find_marks(&self, ix: usize, text: &str) -> Vec<(Range<usize>, HighlightStyle)> {
        self.find_marks_in(ix, Part::Prompt, text)
    }

    /// The marks in part `part` of block `ix`, drawn as `text`.
    pub fn find_marks_in(&self, ix: usize, part: Part, text: &str) -> Vec<(Range<usize>, HighlightStyle)> {
        let find = &self.find;
        if !find.active() || !find.holds(ix, part) {
            return Vec::new();
        }
        let (plain, strong) = mark_colors();
        let drawn = find.compiled.ranges(text);
        let shown = find
            .shown_in(ix, part, self.shifted)
            .and_then(|occurrence| place_of(&drawn, occurrence));
        drawn
            .into_iter()
            .map(|range| {
                let color = if shown.as_ref() == Some(&range) { strong } else { plain };
                let style = HighlightStyle {
                    background_color: Some(color),
                    ..Default::default()
                };
                (range, style)
            })
            .collect()
    }
}

/// Keep parsed Markdown only for rows the virtual list has requested, matched by each block's originating event seq
/// so mid-list insertions under a subagent never drop or re-parse unchanged answers below it.
pub fn retain_texts(
    previous: &[Block],
    previous_starts: &[i64],
    cached: &mut [Option<Entity<TextViewState>>],
    blocks: &[Block],
    starts: &[i64],
    cx: &mut App,
) -> Vec<Option<Entity<TextViewState>>> {
    let plan = sync::plan_text_retention(
        previous,
        previous_starts,
        |ix| cached.get(ix).is_some_and(Option::is_some),
        blocks,
        starts,
    );
    let mut texts = Vec::with_capacity(blocks.len());
    for (ix, step) in plan.into_iter().enumerate() {
        let kept = match step {
            sync::TextMatch::Keep(old_ix) => cached.get_mut(old_ix).and_then(Option::take),
            sync::TextMatch::Update(old_ix) => {
                let view = cached.get_mut(old_ix).and_then(Option::take);
                if let (Some(view), Block::Text(markdown)) = (&view, blocks[ix].inner()) {
                    view.update(cx, |state, cx| state.set_text(&short_links(markdown), cx));
                }
                view
            }
            sync::TextMatch::Fresh => None,
        };
        // Unseen answers stay unparsed until the virtual list requests their row.
        texts.push(kept);
    }
    texts
}

/// The transcript's list: it starts at the end, and follows it while the end shows.
pub fn transcript_list() -> ListState {
    let list = ListState::new(1, ListAlignment::Top, OVERDRAW);
    list.set_follow_mode(FollowMode::Tail);
    list
}
