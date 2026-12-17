//! A Code session's runs of work, folded as the Nexus app's timeline folds them (`work-run.tsx`). The rule is
//! `nexus_workbench::work_folds`: the calls between two answers share a card headed by what they did ("Explored 6
//! files, ran 2 commands"). Cards start closed until the person opens them, including while work runs.
//! Beside a step that matters (an edit, a sub-agent, a plan), four or more routine steps fold into
//! one row. A card past 40 parts offers "Show N earlier steps". A thought reads "Thought for 14 s" and opens to its
//! text.
//!
//! These are the layout rules: which block heads a card or a fold and which rows hide. The rows' drawing is
//! `ui::fold_rows`; the Code view and the side chat own the open states and the clicks.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use gpui_kit::{Div, Stateful};
use nexus_workbench::event::QUESTION_TOOL;
use nexus_workbench::work_folds::{self, Card, Segment, Step};

use crate::code::Block;
use crate::ui::palette::Palette;

/// A card's or a fold's header in the interface's language ("Used 2 tools").
fn summary(steps: &[Step]) -> String {
    work_folds::fold_summary_in(steps, &|text| nexus_desktop_ui::i18n::tr(text).to_string())
}

/// Cards and nested folds can start on the same block, but keep separate disclosure states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Card(i64),
    Fold(i64),
}

impl Key {
    pub fn anchor(self) -> i64 {
        match self {
            Self::Card(anchor) | Self::Fold(anchor) => anchor,
        }
    }
}

/// A card's header or a fold's row, drawn on its first block.
#[derive(Debug, Clone, PartialEq)]
pub struct Head {
    /// Its open state's key: its first block's originating event seq.
    pub key: Key,
    pub label: String,
    /// "6 steps · 1 failed" on a fold; "1 failed" on a card.
    pub facts: Option<String>,
    pub open: bool,
}

/// How block `ix` draws inside its run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Place {
    pub header: Option<Head>,
    /// "Show N earlier steps": the card's key and the steps it hides.
    pub earlier: Option<(i64, usize)>,
    pub fold: Option<Head>,
    /// The block's own row is hidden: its card or its fold is closed, or it is among the earlier steps.
    pub hidden: bool,
    /// The row sits in an open card (one step in), or in an open fold inside it (two).
    pub depth: u8,
}

/// Blocks a run is made of: tool calls and thinking. A `start_session` call that started a subsession is its card
/// (`subsession_card.rs`), which never folds away, as an edit or anything that waits on the person never does.
pub fn in_run(block: &Block) -> bool {
    match block {
        Block::Tool { call, .. } => call.output.as_ref().is_none_or(|output| output.subsession.is_none()),
        Block::Thinking(..) => true,
        _ => false,
    }
}

fn step_of(block: &Block, running: bool) -> Step {
    match block {
        Block::Tool {
            name, error, images, ..
        } => Step::Call {
            name: name.clone(),
            running,
            failed: error.is_some(),
            marked: !images.is_empty(),
        },
        _ => Step::Thinking,
    }
}

/// Originating event seq for block `ix`, or `None` for synthetic rows (`i64::MAX`) or out-of-range indices.
pub fn event_seq(starts: &[i64], ix: usize) -> Option<i64> {
    starts.get(ix).copied().filter(|&seq| seq != i64::MAX)
}

/// Stable `i64` key for block `ix`: its event seq when present, else a negative index fallback that never
/// collides with real event seqs or `SideChat`'s `0..len` indices.
pub fn stable_key(starts: &[i64], ix: usize) -> i64 {
    event_seq(starts, ix).unwrap_or_else(|| -(ix as i64) - 1)
}

/// Per-block fold keys: `Some(seq)` only for blocks that can participate in a work-fold run (`Tool` and
/// `Thinking`), `None` for every other block so shared-`seq` non-fold pairs (`Text`/`Page`, `Turn`/`Error`)
/// never overwrite each other in fold diff maps.
pub fn fold_keys(blocks: &[Block], starts: &[i64]) -> Vec<Option<i64>> {
    debug_assert_eq!(blocks.len(), starts.len());
    blocks
        .iter()
        .enumerate()
        .map(|(ix, block)| in_run(block).then(|| event_seq(starts, ix)).flatten())
        .collect()
}

/// Each block's place. `keys`: each block's stable key (its originating event seq, `CodeView::starts`); `open`: the
/// cards and folds the person opened or closed, by key; `all`: the cards whose earlier steps they asked to see.
pub fn layout(blocks: &[Block], keys: &[i64], open: &HashMap<Key, bool>, all: &HashSet<i64>) -> Vec<Place> {
    debug_assert_eq!(blocks.len(), keys.len());
    let mut places = vec![Place::default(); blocks.len()];
    let key = |ix: usize| stable_key(keys, ix);
    // The last block of the agent's work: a run that reaches it is the turn's work in progress.
    let tail = crate::code::work_tail(blocks);
    let mut ix = 0;
    while ix < blocks.len() {
        if !in_run(&blocks[ix]) {
            ix += 1;
            continue;
        }
        let mut members = Vec::new();
        let mut end = ix;
        while end < blocks.len() && in_run(&blocks[end]) {
            if !matches!(&blocks[end], Block::Tool { name, .. } if hidden_tool(name)) {
                members.push(end);
            }
            end += 1;
        }
        ix = end;
        let live = tail.is_some_and(|tail| tail < end);
        let last = members.last().copied();
        let steps: Vec<Step> = members
            .iter()
            .map(|&at| step_of(&blocks[at], live && Some(at) == last))
            .collect();
        for card in work_folds::cards(&steps, live) {
            let Card::Tools {
                steps: range, parts, ..
            } = card
            else {
                continue;
            };
            if range.len() < 2 {
                continue;
            }
            let run = &steps[range.clone()];
            let first = members[range.start];
            let card_key = key(first);
            let is_open = open.get(&Key::Card(card_key)).copied().unwrap_or(false);
            let failed = work_folds::fold_failures(run);
            places[first].header = Some(Head {
                key: Key::Card(card_key),
                label: summary(run),
                facts: (failed > 0)
                    .then(|| nexus_desktop_ui::i18n::tr("{failed} failed").replace("{failed}", &failed.to_string())),
                open: is_open,
            });
            let rows: Vec<usize> = range.clone().map(|step| members[step]).collect();
            if !is_open {
                for at in rows {
                    places[at].hidden = true;
                }
                continue;
            }
            for &at in &rows {
                places[at].depth = 1;
            }
            let hidden = if all.contains(&card_key) {
                0
            } else {
                parts.len().saturating_sub(work_folds::RUN_TAIL)
            };
            if hidden > 0 {
                let mut count = 0;
                for part in &parts[..hidden] {
                    let steps_of: Range<usize> = match part {
                        Segment::Step(at) => *at..*at + 1,
                        Segment::Fold(fold) => fold.clone(),
                    };
                    count += steps_of.len();
                    for step in steps_of {
                        places[members[step]].hidden = true;
                    }
                }
                places[first].earlier = Some((card_key, count));
            }
            for part in &parts[hidden..] {
                let Segment::Fold(fold) = part else {
                    continue;
                };
                let fold_first = members[fold.start];
                let fold_key = key(fold_first);
                let fold_open = open.get(&Key::Fold(fold_key)).copied().unwrap_or(false);
                places[fold_first].fold = Some(Head {
                    key: Key::Fold(fold_key),
                    label: summary(&steps[fold.clone()]),
                    facts: Some(work_folds::fold_facts(&steps[fold.clone()])),
                    open: fold_open,
                });
                for step in fold.clone() {
                    let place = &mut places[members[step]];
                    place.hidden = !fold_open;
                    place.depth = 2;
                }
            }
        }
    }
    places
}

/// Indices in `new` whose block's [`Place`] changed relative to `old`, matching each fold-eligible block by its
/// stable key (`fold_keys`). Mid-list insertions shift indices without marking unchanged cards for remeasurement.
pub fn changed_indices(old_keys: &[Option<i64>], old: &[Place], new_keys: &[Option<i64>], new: &[Place]) -> Vec<usize> {
    let previous: HashMap<i64, &Place> = old_keys
        .iter()
        .zip(old)
        .filter_map(|(&key, place)| key.map(|key| (key, place)))
        .collect();
    let default = Place::default();
    new_keys
        .iter()
        .zip(new)
        .enumerate()
        .filter_map(|(ix, (&key, place))| {
            let was = key.and_then(|key| previous.get(&key).copied()).unwrap_or(&default);
            (was != place).then_some(ix)
        })
        .collect()
}

/// Tools whose calls take no row. `ToolSearch` is the agent's plumbing: it loads a deferred tool's definition (its
/// summary reads `select:mcp__nexus__createPage`), and the tool's own call follows, and shows. A question's call is
/// said by its "Asked you a question" line, as the Nexus app places no row for it (`timeline.ts`).
/// Waiting on and messaging a subsession are said by its card (the app's `subsession_card.rs`), which updates in place.
pub fn hidden_tool(name: &str) -> bool {
    matches!(name, "ToolSearch" | QUESTION_TOOL) || said_by_card(name)
}

/// The nexus_app tools whose rows the card says instead: waiting on a subsession and messaging it. Their calls always
/// concern the caller's own subsessions, so the row needs no reading of its input.
pub fn said_by_card(tool: &str) -> bool {
    let tool = tool.strip_prefix("mcp__nexus_app__").unwrap_or(tool);
    matches!(tool, "wait_sessions" | "message_session")
}

/// The rows a card or fold just showed or hid, by key: when, and the rail depth they draw at while they ease
/// (`motion::reveal`). A row closed at rest builds nothing; one that just closed draws until it has folded away.
#[derive(Default)]
pub struct Moving(HashMap<i64, (Instant, u8)>);

impl Moving {
    /// Note the blocks whose hidden state changed from `old` to `new`, matched by stable fold key, at the deeper of
    /// their two rail depths. Unseen keys start at rest rather than animating in.
    pub fn note(&mut self, old_keys: &[Option<i64>], old: &[Place], new_keys: &[Option<i64>], new: &[Place]) {
        let now = Instant::now();
        self.0.retain(|_, (at, _)| now.duration_since(*at) < MOVING);
        let previous: HashMap<i64, &Place> = old_keys
            .iter()
            .zip(old)
            .filter_map(|(&key, place)| key.map(|key| (key, place)))
            .collect();
        for (&key, place) in new_keys.iter().zip(new) {
            let Some(key) = key else {
                continue;
            };
            if let Some(was) = previous.get(&key)
                && was.hidden != place.hidden
            {
                self.0.insert(key, (now, was.depth.max(place.depth)));
            }
        }
    }

    /// Block `key`'s rail depth while it eases in or out; `None` at rest.
    pub fn depth(&self, key: i64) -> Option<u8> {
        self.0
            .get(&key)
            .filter(|(at, _)| at.elapsed() < MOVING)
            .map(|(_, depth)| *depth)
    }
}

/// How long a row that a card or fold hid keeps drawing: the fold's own time and a margin, so it never cuts short.
const MOVING: Duration = Duration::from_millis(crate::ui::motion::COLLAPSE.as_millis() as u64 * 2);

/// A card's header or a fold's row (`ui::fold_rows::head_row`). Its owner opens it.
pub fn head_row(kind: &'static str, head: &Head, depth: u8, palette: Palette) -> Stateful<Div> {
    crate::ui::fold_rows::head_row(
        kind,
        head.key.anchor(),
        &head.label,
        head.facts.as_deref(),
        head.open,
        depth,
        palette,
    )
}

#[cfg(test)]
#[path = "code_folds_tests.rs"]
mod tests;
