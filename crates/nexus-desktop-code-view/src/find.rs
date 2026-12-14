//! Find in a Code session: what it reads in each block (`find_parts`), its scopes, its matches and their counts, the
//! field's own keys, and its state in the open session (`CodeFind`) with what it opened to show a match (`Opening`).
//! The app's `workspace/code_find.rs` drives it from the bar and the transcript, and draws the bar.

use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::component::input::InputState;
use gpui_kit::component::text::TextViewState;
use gpui_kit::*;
use nexus_desktop_sessions::code::Block;
use nexus_desktop_sessions::code_folds::Key;
use nexus_desktop_ui::find_bar::Toggle;
use smallvec::{SmallVec, smallvec};

use crate::find_query::{FindOptions, Query};

/// How many frames a step waits for its block to be laid out (after find opened what hid it) and its answer's text view
/// to be made, before it gives up scrolling to it.
pub const REVEAL_TRIES: u8 = 12;

/// A pass that reads more text not counted before than this counts on the background executor.
pub const BACKGROUND_BYTES: usize = 4 << 20;

/// Which part of a block a match sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    /// Your message.
    Prompt,
    /// The agent's answer.
    Answer,
    Thinking,
    /// A tool row's summary ("Read crates/auth/src/login.rs").
    ToolCall,
    /// What a call gave back, or what a failed one said.
    ToolOutput,
    /// An error and what the agent printed with it.
    Error,
    /// What a sub-agent was asked.
    Agent,
}

impl Part {
    /// The footer's name for `count` matches in this part: "1 answer", "9 tool output".
    pub fn count_label(self, count: usize) -> String {
        let (one, many) = match self {
            Part::Prompt => ("message", "messages"),
            Part::Answer => ("answer", "answers"),
            Part::Thinking => ("thinking", "thinking"),
            Part::ToolCall => ("tool call", "tool calls"),
            Part::ToolOutput => ("tool output", "tool output"),
            Part::Error => ("error", "errors"),
            Part::Agent => ("sub-agent task", "sub-agent tasks"),
        };
        format!("{count} {}", if count == 1 { one } else { many })
    }
}

/// What find reads: everything, or one kind of part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Scope {
    #[default]
    Everywhere,
    /// Your messages and the agent's answers: what find read before it read the rest.
    MessagesAndAnswers,
    /// Tool calls, their output, and what sub-agents were asked.
    Tools,
    Thinking,
}

impl Scope {
    /// The scope menu's rows, in order.
    pub const ALL: [Scope; 4] = [
        Scope::Everywhere,
        Scope::MessagesAndAnswers,
        Scope::Tools,
        Scope::Thinking,
    ];

    /// What the scope chip and its menu say.
    pub fn label(self) -> &'static str {
        match self {
            Scope::Everywhere => "Everywhere",
            Scope::MessagesAndAnswers => "Messages and answers",
            Scope::Tools => "Tools",
            Scope::Thinking => "Thinking",
        }
    }

    /// Whether this scope reads `part`. Errors are read only Everywhere.
    pub fn holds(self, part: Part) -> bool {
        match self {
            Scope::Everywhere => true,
            Scope::MessagesAndAnswers => matches!(part, Part::Prompt | Part::Answer),
            Scope::Tools => matches!(part, Part::ToolCall | Part::ToolOutput | Part::Agent),
            Scope::Thinking => part == Part::Thinking,
        }
    }
}

/// One place the text sits: the `occurrence`th (from 0) in part `part` of block `block`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindMatch {
    pub block: usize,
    pub part: Part,
    pub occurrence: usize,
}

/// The parts of a block find reads, with their text; empty for a block it skips. A linked session's message is skipped;
/// a sub-agent's block reads as the block it holds.
pub fn find_parts(block: &Block) -> SmallVec<[(Part, &str); 2]> {
    let mut parts = SmallVec::new();
    match block {
        Block::User { text, from: None, .. } => parts.push((Part::Prompt, text.as_str())),
        Block::Text(text) => parts.push((Part::Answer, text.as_str())),
        Block::Thinking(text, _) => parts.push((Part::Thinking, text.as_str())),
        Block::Tool {
            summary, call, error, ..
        } => {
            parts.push((Part::ToolCall, summary.as_str()));
            let output = error
                .as_deref()
                .or_else(|| call.output.as_ref().map(|output| output.text.as_str()));
            if let Some(output) = output {
                parts.push((Part::ToolOutput, output));
            }
        }
        Block::Error(text, detail) => {
            parts.push((Part::Error, text.as_str()));
            if let Some(detail) = detail {
                parts.push((Part::Error, detail.as_str()));
            }
        }
        Block::Agent(row) => {
            if let Some(prompt) = &row.prompt {
                parts.push((Part::Agent, prompt.as_str()));
            }
        }
        Block::Inside { block, .. } => return find_parts(block),
        _ => {}
    }
    parts
}

/// Every place `query` sits in the blocks find reads, oldest first (`findMatches`).
pub fn find_matches(blocks: &[Block], query: &str, scope: Scope) -> Vec<FindMatch> {
    let query = Query::new(query, FindOptions::default()).expect("a plain query compiles");
    let parts = blocks.iter().enumerate().flat_map(|(ix, block)| {
        find_parts(block)
            .into_iter()
            .filter(|(part, _)| scope.holds(*part))
            .map(move |(part, text)| (ix, part, text))
    });
    matches_by(parts, |_, _, text| query.ranges(text).len())
}

/// The text of a message or an answer in a sub-agent's view, where only its part shows: its answers, its task and the
/// lead's messages to it (`CodeView::focus`). `place`: where a block draws there, None when it does not.
pub fn focused_text(block: &Block, place: Option<usize>) -> Option<&str> {
    place?;
    match block.inner() {
        Block::Agent(row) => row.prompt.as_deref(),
        Block::User { text, .. } | Block::Text(text) => Some(text),
        _ => None,
    }
}

/// The parts find reads in a sub-agent's view, where only its part shows (`CodeView::focus`). The lead's messages to it
/// read as prompts. `place`: where a block draws there, None when it does not.
pub fn focused_parts(block: &Block, place: Option<usize>) -> SmallVec<[(Part, &str); 2]> {
    if place.is_none() {
        return SmallVec::new();
    }
    match block.inner() {
        Block::User { text, .. } => smallvec![(Part::Prompt, text.as_str())],
        inner => find_parts(inner),
    }
}

/// The matches, `parts` being each part find reads (its block, its kind, its text), in order, `count` how many
/// matches a part holds. Two texts of one kind in a block (an error and its detail) number their matches on.
pub fn matches_by<'a>(
    parts: impl IntoIterator<Item = (usize, Part, &'a str)>,
    mut count: impl FnMut(usize, Part, &str) -> usize,
) -> Vec<FindMatch> {
    let mut found = Vec::new();
    let mut last: Option<(usize, Part)> = None;
    let mut next = 0;
    for (block, part, text) in parts {
        if last != Some((block, part)) {
            last = Some((block, part));
            next = 0;
        }
        let count = count(block, part, text);
        found.extend((next..next + count).map(|occurrence| FindMatch {
            block,
            part,
            occurrence,
        }));
        next += count;
    }
    found
}

/// How many matches each part holds, in the parts' order, without the empty ones.
pub fn part_counts(matches: &[FindMatch]) -> Vec<(Part, usize)> {
    let mut counts: std::collections::BTreeMap<Part, usize> = std::collections::BTreeMap::new();
    for found in matches {
        *counts.entry(found.part).or_insert(0) += 1;
    }
    counts.into_iter().collect()
}

/// The footer's split of the count by kind: "11 answers · 9 tool output · 3 thinking". Empty with no match.
pub fn breakdown(counts: &[(Part, usize)]) -> String {
    counts
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(part, count)| part.count_label(*count))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What the other scopes hold, for a scope that holds no match: each other scope with its count, in the menu's order,
/// without the empty ones. `counts`: how many matches each part holds, in every scope.
pub fn other_scopes(counts: &[(Part, usize)], scope: Scope) -> Vec<(Scope, usize)> {
    Scope::ALL
        .into_iter()
        .filter(|other| *other != scope)
        .map(|other| {
            let count = counts
                .iter()
                .filter(|(part, _)| other.holds(*part))
                .map(|(_, count)| count)
                .sum();
            (other, count)
        })
        .filter(|(_, count)| *count > 0)
        .collect()
}

/// The bar's count: "3 of 12", "No matches" for none, "Searching… 12" while the older pages are read, with the matches
/// found so far. Empty with no text (`countLabel`). `at` is the place of the match shown.
pub fn count_label(query: &str, at: Option<usize>, count: usize, searching: bool) -> String {
    if query.is_empty() {
        String::new()
    } else if searching && count > 0 {
        format!("Searching… {count}")
    } else if searching {
        "Searching…".into()
    } else if count == 0 {
        "No matches".into()
    } else {
        format!("{} of {}", at.map_or(0, |at| at + 1), count)
    }
}

/// The drawn place of the `occurrence`th match among `drawn`: the last one drawn stands in when it draws fewer
/// (`find-marks.ts`'s `placeOf`).
pub fn place_of(drawn: &[Range<usize>], occurrence: usize) -> Option<Range<usize>> {
    drawn.get(occurrence.min(drawn.len().checked_sub(1)?)).cloned()
}

/// What a key in the find field does, before the session sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKey {
    /// Esc: find closes.
    Close,
    /// Up and Down: the previous or next match.
    Step(isize),
    /// Alt+C, Alt+W, Alt+R: a toggle flips.
    Toggle(Toggle),
}

/// The find field's own keys: Esc, Up and Down with no modifier, and Alt (alone) with C, W or R. None for any other
/// key, which goes on to the session.
pub fn field_key(keystroke: &Keystroke) -> Option<FieldKey> {
    let modifiers = &keystroke.modifiers;
    let plain = !modifiers.modified();
    let alt = modifiers.alt && !modifiers.control && !modifiers.platform && !modifiers.shift && !modifiers.function;
    match keystroke.key.as_str() {
        "escape" if plain => Some(FieldKey::Close),
        "up" if plain => Some(FieldKey::Step(-1)),
        "down" if plain => Some(FieldKey::Step(1)),
        "c" if alt => Some(FieldKey::Toggle(Toggle::Case)),
        "w" if alt => Some(FieldKey::Toggle(Toggle::Word)),
        "r" if alt => Some(FieldKey::Toggle(Toggle::Regex)),
        _ => None,
    }
}

/// What a window keeps of its Code sessions' find: the toggles, the scope, and the last query (for Find next with find
/// closed). Each session's find starts with them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kept {
    pub options: FindOptions,
    pub scope: Scope,
    pub query: String,
}

/// Find's state in the open Code session. A new session's view starts it closed and empty.
#[derive(Default)]
pub struct CodeFind {
    pub open: bool,
    pub input: Option<(Entity<InputState>, Subscription)>,
    pub query: String,
    /// The bar's toggles.
    pub options: FindOptions,
    /// `query` compiled with `options`.
    pub compiled: Query,
    /// What find reads.
    pub scope: Scope,
    /// New with each query: a mark painted for an older one is painted again.
    pub version: u64,
    /// What `matches` was found for: the query, the scope and the transcript as read.
    pub stamp: u64,
    /// The matches in the scope.
    pub matches: Vec<FindMatch>,
    /// How many matches each part holds, in every scope: the footer's split, and what the other scopes hold.
    pub counts: Vec<(Part, usize)>,
    /// How many matches each part of each block holds, in the scope.
    pub per_block: HashMap<(usize, Part), usize>,
    /// The match shown: its block counted from the first block the view ever showed (blocks an older page puts above
    /// do not move it), its part and its occurrence.
    pub shown: Option<(isize, Part, usize)>,
    /// Scroll to the match shown, for so many more frames, until its text view takes the request.
    pub reveal: u8,
    /// The block just scrolled to: the next frame moves it off the top edge, under the bar.
    pub settle: Option<usize>,
    /// Each part's count, kept while its text and the query stay as they were, by (anchor, part, which text of that
    /// part in the block): (text length, count).
    pub cache: HashMap<CacheKey, (usize, usize)>,
    /// The count running on the background executor, and the query version it counts for.
    pub counting: Option<(u64, Task<()>)>,
    /// The answers' text views with marks painted, and what they were painted for.
    pub painted: HashMap<EntityId, (WeakEntity<TextViewState>, u64)>,
    /// What find opened to show the match shown (`find_reveal.rs`), outermost first.
    pub opened: Vec<Opening>,
    /// Why the regular expression typed does not parse. `compiled` stays the last good one meanwhile.
    pub error: Option<String>,
    /// The scope menu is open.
    pub scope_menu: bool,
}

/// A part's place in `CodeFind::cache`: its block's anchor, its kind, and which text of that kind in the block.
pub type CacheKey = (isize, Part, u8);

impl CodeFind {
    pub fn at(&self, shifted: usize) -> Option<usize> {
        let (anchor, part, occurrence) = self.shown?;
        let block = usize::try_from(anchor + shifted as isize).ok()?;
        self.matches.iter().position(|found| {
            *found
                == FindMatch {
                    block,
                    part,
                    occurrence,
                }
        })
    }

    /// The occurrence shown in part `part` of block `ix`, if the match shown is there.
    pub fn shown_in(&self, ix: usize, part: Part, shifted: usize) -> Option<usize> {
        let (anchor, shown_part, occurrence) = self.shown?;
        (anchor + shifted as isize == ix as isize && shown_part == part).then_some(occurrence)
    }

    /// Whether part `part` of block `ix` holds a match in the scope.
    pub fn holds(&self, ix: usize, part: Part) -> bool {
        self.per_block.contains_key(&(ix, part))
    }

    /// Show `found`, by its anchor.
    pub fn show(&mut self, found: FindMatch, shifted: usize) {
        self.shown = Some((found.block as isize - shifted as isize, found.part, found.occurrence));
        self.reveal = REVEAL_TRIES;
    }

    /// Whether a count runs on the background executor.
    pub fn counting(&self) -> bool {
        self.counting.is_some()
    }

    pub fn active(&self) -> bool {
        self.open && !self.query.is_empty()
    }

    /// The query, compiled with the bar's options.
    pub fn query(&self) -> &Query {
        &self.compiled
    }

    /// Close find. What it opened for the match shown stays open, now the person's, so the match stays in view and
    /// the transcript does not move. Returns the texts it marked, for the caller to clear.
    pub fn close(&mut self) -> HashMap<EntityId, (WeakEntity<TextViewState>, u64)> {
        self.open = false;
        self.scope_menu = false;
        self.opened.clear();
        std::mem::take(&mut self.painted)
    }
}

/// One thing find opened to show a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opening {
    /// A card or a fold: `fold_open[key] = true`.
    Fold(Key),
    /// A card's earlier steps: `fold_all` holds the card.
    Earlier(i64),
    /// A tool row, by call: `open_tools`.
    Tool(String),
    /// A tool row's whole output, for a match past the lines it shows: `all_output`.
    AllOutput(String),
    /// A failed tool row's error, by call: `open_errors`.
    Failed(String),
    /// A thought, by its key: `thoughts_open`.
    Thought(i64),
    /// A sub-agent's row, by call: `open_agents`.
    Agent(String),
}

#[cfg(test)]
mod tests {
    use super::{
        FindMatch, Part, Scope, breakdown, count_label, find_matches, find_parts, other_scopes, part_counts, place_of,
    };
    use nexus_desktop_sessions::code::{AgentEnd, AgentRow, Block, ToolCall, ToolOutput};

    fn user(seq: i64, text: &str, linked: bool) -> Block {
        let from = linked.then(|| nexus_workbench::event::Sender::Session {
            thread_id: "lead".into(),
            title: "Lead".into(),
        });
        Block::User {
            seq,
            at: 0,
            text: text.into(),
            from,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    fn found(places: &[(usize, Part, usize)]) -> Vec<FindMatch> {
        places
            .iter()
            .map(|&(block, part, occurrence)| FindMatch {
                block,
                part,
                occurrence,
            })
            .collect()
    }

    fn tool(summary: &str, output: Option<&str>, error: Option<&str>) -> Block {
        Block::Tool {
            call_id: "bash".into(),
            name: "Bash".into(),
            summary: summary.into(),
            error: error.map(Into::into),
            edit: None,
            images: Vec::new(),
            call: Box::new(ToolCall {
                id: "bash".into(),
                input: serde_json::Value::Null,
                output: output.map(|text| ToolOutput {
                    text: text.into(),
                    ..Default::default()
                }),
            }),
        }
    }

    fn agent(prompt: &str) -> Block {
        Block::Agent(Box::new(AgentRow::of(
            "task",
            &serde_json::json!({ "prompt": prompt }),
            None,
        )))
    }

    const NONE: [(Part, &str); 0] = [];

    fn parts(block: &Block) -> Vec<(Part, &str)> {
        find_parts(block).into_vec()
    }

    // `find-logic.test.ts`'s cases, over the transcript's blocks.
    #[test]
    fn finds_every_place_in_your_prompts_and_the_answers_in_any_case_oldest_first() {
        let blocks = vec![
            user(1, "Fix the login test", false),
            Block::Thinking("login".into(), None),
            Block::Text("The LOGIN test failed: login() threw.".into()),
            Block::Error("login".into(), None),
            user(7, "login again", true),
        ];
        assert_eq!(
            find_matches(&blocks, "login", Scope::MessagesAndAnswers),
            found(&[(0, Part::Prompt, 0), (2, Part::Answer, 0), (2, Part::Answer, 1)])
        );
        assert_eq!(
            find_matches(&blocks, "login", Scope::Everywhere),
            found(&[
                (0, Part::Prompt, 0),
                (1, Part::Thinking, 0),
                (2, Part::Answer, 0),
                (2, Part::Answer, 1),
                (3, Part::Error, 0),
            ])
        );
    }

    // One case per `Block` variant: what find reads in it.
    #[test]
    fn a_message_you_sent_is_read_and_a_linked_sessions_is_not() {
        assert_eq!(parts(&user(1, "login", false)), [(Part::Prompt, "login")]);
        assert_eq!(parts(&user(1, "login", true)), NONE);
    }

    #[test]
    fn an_answer_and_a_thought_are_read() {
        assert_eq!(parts(&Block::Text("login".into())), [(Part::Answer, "login")]);
        assert_eq!(
            parts(&Block::Thinking("login".into(), Some(3))),
            [(Part::Thinking, "login")]
        );
    }

    #[test]
    fn a_tool_row_reads_its_summary_and_its_output_or_its_error() {
        assert_eq!(
            parts(&tool("cargo test", Some("1 failed"), None)),
            [(Part::ToolCall, "cargo test"), (Part::ToolOutput, "1 failed")]
        );
        assert_eq!(
            parts(&tool("cargo test", Some("raw"), Some("exit 1"))),
            [(Part::ToolCall, "cargo test"), (Part::ToolOutput, "exit 1")]
        );
        assert_eq!(parts(&tool("cargo test", None, None)), [(Part::ToolCall, "cargo test")]);
    }

    #[test]
    fn an_error_reads_both_its_fields() {
        assert_eq!(
            parts(&Block::Error("failed".into(), Some("stderr".into()))),
            [(Part::Error, "failed"), (Part::Error, "stderr")]
        );
        assert_eq!(parts(&Block::Error("failed".into(), None)), [(Part::Error, "failed")]);
        // Two texts of one kind number their matches on.
        let blocks = vec![Block::Error("login".into(), Some("login".into()))];
        assert_eq!(
            find_matches(&blocks, "login", Scope::Everywhere),
            found(&[(0, Part::Error, 0), (0, Part::Error, 1)])
        );
    }

    #[test]
    fn a_sub_agent_reads_its_task_and_its_steps_read_as_themselves() {
        assert_eq!(parts(&agent("Fix CI")), [(Part::Agent, "Fix CI")]);
        let deep = Block::Inside {
            path: vec!["a".into(), "b".into()],
            block: Box::new(tool("grep", Some("retry_after"), None)),
        };
        assert_eq!(
            parts(&deep),
            [(Part::ToolCall, "grep"), (Part::ToolOutput, "retry_after")]
        );
        let end = Block::AgentEnd(Box::new(AgentEnd {
            call_id: "a".into(),
            running: false,
            empty: false,
            outcome: Some("done".into()),
        }));
        assert_eq!(parts(&end), NONE);
    }

    #[test]
    fn the_rest_of_the_blocks_are_not_read() {
        let blocks = [
            Block::Setup(Box::new(nexus_workbench::setup_timeline::SetupRow::new("setup"))),
            Block::Turn {
                seq: 1,
                at: 0,
                status: nexus_workbench::event::TurnStatus::Completed,
                duration_ms: 0,
                cost_usd: None,
                tokens: 0,
                model: None,
                agent: None,
                reverted: false,
            },
            Block::Omitted,
            Block::Notice("login".into()),
            Block::Page {
                page_id: "pag_1".into(),
                title: Some("login".into()),
                turn: 0,
                seq: 1,
                written: false,
            },
            Block::Approval {
                request_id: "r".into(),
                tool: "Bash".into(),
                summary: "login".into(),
                description: None,
                input: serde_json::Value::Null,
                suggestions: Vec::new(),
                answer: None,
                moved: false,
                message: None,
            },
            Block::Queued {
                seq: 1,
                text: "login".into(),
            },
            Block::Plan(Vec::new()),
        ];
        for block in &blocks {
            assert_eq!(parts(block), NONE, "{block:?}");
        }
    }

    #[test]
    fn a_scope_reads_only_its_parts() {
        let blocks = vec![
            user(1, "token", false),
            Block::Thinking("token".into(), None),
            tool("token", Some("token token"), None),
            agent("token"),
            Block::Text("token".into()),
        ];
        let count = |scope| find_matches(&blocks, "token", scope).len();
        assert_eq!(count(Scope::Everywhere), 7);
        assert_eq!(count(Scope::MessagesAndAnswers), 2);
        assert_eq!(count(Scope::Tools), 4);
        assert_eq!(count(Scope::Thinking), 1);
    }

    #[test]
    fn the_footer_splits_the_count_by_kind() {
        let blocks = vec![
            Block::Text("retry_after retry_after".into()),
            tool("grep retry_after", Some("retry_after"), None),
            Block::Thinking("retry_after".into(), None),
        ];
        let all = find_matches(&blocks, "retry_after", Scope::Everywhere);
        assert_eq!(
            breakdown(&part_counts(&all)),
            "2 answers · 1 thinking · 1 tool call · 1 tool output"
        );
        assert_eq!(breakdown(&[(Part::Answer, 1), (Part::Error, 0)]), "1 answer");
        assert_eq!(breakdown(&[]), "");
    }

    #[test]
    fn reads_the_text_as_typed() {
        let blocks = vec![
            user(1, "Fix the login test", false),
            Block::Text("The LOGIN test failed: login() threw.".into()),
        ];
        let find = |query| find_matches(&blocks, query, Scope::Everywhere);
        assert!(find("t").len() > 3);
        assert_eq!(find("login()"), found(&[(1, Part::Answer, 0)]));
        assert_eq!(find(" test").len(), 2);
        assert_eq!(find(""), Vec::new());
    }

    #[test]
    fn the_count_says_which_match_of_how_many_none_or_that_it_is_still_reading() {
        assert_eq!(count_label("login", Some(2), 12, false), "3 of 12");
        assert_eq!(count_label("login", None, 0, false), "No matches");
        // While the older pages are read, the matches found so far: they can be stepped through already.
        assert_eq!(count_label("login", Some(0), 3, true), "Searching… 3");
        assert_eq!(count_label("login", None, 0, true), "Searching…");
        assert_eq!(count_label("", None, 0, false), "");
    }

    #[test]
    fn the_field_takes_esc_the_arrows_and_alt_c_w_r() {
        use super::{FieldKey, field_key};
        use gpui_kit::Keystroke;
        use nexus_desktop_ui::find_bar::Toggle;
        let key = |stroke: &'static str| field_key(&Keystroke::parse(stroke).expect(stroke));
        assert_eq!(key("escape"), Some(FieldKey::Close));
        assert_eq!(key("up"), Some(FieldKey::Step(-1)));
        assert_eq!(key("down"), Some(FieldKey::Step(1)));
        assert_eq!(key("alt-c"), Some(FieldKey::Toggle(Toggle::Case)));
        assert_eq!(key("alt-w"), Some(FieldKey::Toggle(Toggle::Word)));
        assert_eq!(key("alt-r"), Some(FieldKey::Toggle(Toggle::Regex)));
        // Anything else goes on to the session or the field: typing, Shift+Esc, Ctrl+Alt+C, Alt+Shift+R.
        for stroke in [
            "c",
            "r",
            "shift-escape",
            "ctrl-up",
            "ctrl-alt-c",
            "alt-shift-r",
            "cmd-alt-w",
            "alt-x",
        ] {
            assert_eq!(key(stroke), None, "{stroke}");
        }
    }

    #[test]
    fn closing_leaves_open_what_find_opened_for_the_match_shown() {
        use super::CodeFind;
        use super::Opening;
        let mut find = CodeFind {
            open: true,
            scope_menu: true,
            opened: vec![Opening::Thought(4)],
            ..CodeFind::default()
        };
        assert!(find.close().is_empty());
        assert!(!find.open && !find.scope_menu);
        // Forgotten, not undone: the next step or find does not close it under the person.
        assert!(find.opened.is_empty());
    }

    #[test]
    fn a_scope_with_no_match_says_what_the_others_hold() {
        let counts = [(Part::Answer, 2), (Part::ToolOutput, 9), (Part::Error, 1)];
        assert_eq!(
            other_scopes(&counts, Scope::Thinking),
            [
                (Scope::Everywhere, 12),
                (Scope::MessagesAndAnswers, 2),
                (Scope::Tools, 9)
            ]
        );
        // An error is read only Everywhere.
        assert_eq!(
            other_scopes(&[(Part::Error, 1)], Scope::Tools),
            [(Scope::Everywhere, 1)]
        );
        assert!(other_scopes(&[], Scope::Tools).is_empty());
        assert_eq!(
            Scope::ALL.map(Scope::label),
            ["Everywhere", "Messages and answers", "Tools", "Thinking"]
        );
    }

    #[test]
    fn an_answer_drawing_fewer_matches_marks_its_last_one_drawn() {
        let drawn = vec![0..5, 10..15];
        assert_eq!(place_of(&drawn, 0), Some(0..5));
        assert_eq!(place_of(&drawn, 1), Some(10..15));
        assert_eq!(place_of(&drawn, 4), Some(10..15));
        assert_eq!(place_of(&[], 0), None);
    }
}
