//! Find opens what hides the match it shows, and closes it again when it moves on (the "Session navigation" design,
//! board S1). A match can sit in a closed card or fold (`code_folds.rs`), among a card's earlier steps, in a tool row's
//! output (`tool_body.rs`), past the lines that row shows, in a failed row's error, in a thought, or under sub-agent
//! rows. `openings` lists what must open for it to draw; `CodeFind::opened` keeps what find opened, and moving to
//! another match or closing find undoes only that, and only where the state is still what find set: a fold the person
//! toggled since stays as they left it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use nexus_workbench::tool_rows;

use super::code_find::{FindMatch, Part};
use super::code_folds::{self, Key, Place};
use super::code_view::CodeView;
use super::find_query::Query;
use crate::code::Block;

pub(super) use nexus_desktop_code_view::find::Opening;

/// What decides whether a block draws: the transcript and the rows open in it, as `CodeView` holds them.
pub(super) struct Shown<'a> {
    pub blocks: &'a [Block],
    pub starts: &'a [i64],
    pub folds: &'a [Place],
    pub fold_open: &'a HashMap<Key, bool>,
    pub fold_all: &'a HashSet<i64>,
    pub open_tools: &'a HashSet<String>,
    pub all_output: &'a HashSet<String>,
    pub open_errors: &'a HashSet<String>,
    pub thoughts_open: &'a HashSet<i64>,
    pub open_agents: &'a HashMap<String, bool>,
}

impl<'a> Shown<'a> {
    fn of(view: &'a CodeView) -> Self {
        Shown {
            blocks: &view.blocks,
            starts: &view.starts,
            folds: &view.folds,
            fold_open: &view.fold_open,
            fold_all: &view.fold_all,
            open_tools: &view.open_tools,
            all_output: &view.all_output,
            open_errors: &view.open_errors,
            thoughts_open: &view.thoughts_open,
            open_agents: &view.open_agents,
        }
    }
}

/// The rows a view keeps open, to change.
pub(super) struct Open<'a> {
    pub fold_open: &'a mut HashMap<Key, bool>,
    pub fold_all: &'a mut HashSet<i64>,
    pub open_tools: &'a mut HashSet<String>,
    pub all_output: &'a mut HashSet<String>,
    pub open_errors: &'a mut HashSet<String>,
    pub thoughts_open: &'a mut HashSet<i64>,
    pub open_agents: &'a mut HashMap<String, bool>,
}

impl<'a> Open<'a> {
    fn of(view: &'a mut CodeView) -> Self {
        Open {
            fold_open: &mut view.fold_open,
            fold_all: &mut view.fold_all,
            open_tools: &mut view.open_tools,
            all_output: &mut view.all_output,
            open_errors: &mut view.open_errors,
            thoughts_open: &mut view.thoughts_open,
            open_agents: &mut view.open_agents,
        }
    }

    /// Open what `opening` names, or close it again when it is still open. True when anything changed.
    pub(super) fn set(&mut self, opening: &Opening, open: bool) -> bool {
        fn flip<T: Eq + std::hash::Hash + Clone>(set: &mut HashSet<T>, item: &T, open: bool) -> bool {
            if open {
                set.insert(item.clone())
            } else {
                set.remove(item)
            }
        }
        fn flag<T: Eq + std::hash::Hash + Clone>(map: &mut HashMap<T, bool>, item: &T, open: bool) -> bool {
            match (open, map.get(item).copied()) {
                (true, Some(true)) => false,
                (true, _) => {
                    map.insert(item.clone(), true);
                    true
                }
                // Back to how it starts, closed, only while it is as find left it.
                (false, Some(true)) => {
                    map.remove(item);
                    true
                }
                (false, _) => false,
            }
        }
        match opening {
            Opening::Fold(key) => flag(self.fold_open, key, open),
            Opening::Earlier(card) => flip(self.fold_all, card, open),
            Opening::Tool(call) => flip(self.open_tools, call, open),
            Opening::AllOutput(call) => flip(self.all_output, call, open),
            Opening::Failed(call) => flip(self.open_errors, call, open),
            Opening::Thought(key) => flip(self.thoughts_open, key, open),
            Opening::Agent(call) => flag(self.open_agents, call, open),
        }
    }
}

/// What must open for match `found` to draw, outermost first: the sub-agent rows above it, its card, a fold in it or the
/// card's earlier steps, then its own row, thought or error, and the rest of a long output. Empty when it shows already.
pub(super) fn openings(shown: &Shown, found: FindMatch, query: &Query) -> Vec<Opening> {
    let ix = found.block;
    let Some(block) = shown.blocks.get(ix) else {
        return Vec::new();
    };
    let mut out: Vec<Opening> = block
        .path()
        .iter()
        .filter(|call| !shown.open_agents.get(*call).copied().unwrap_or(false))
        .map(|call| Opening::Agent(call.clone()))
        .collect();
    out.extend(work_openings(shown, ix));
    match (found.part, block.inner()) {
        (Part::Thinking, Block::Thinking(..)) => {
            let key = code_folds::stable_key(shown.starts, ix);
            if !shown.thoughts_open.contains(&key) {
                out.push(Opening::Thought(key));
            }
        }
        (
            Part::ToolOutput,
            Block::Tool {
                call_id,
                error: Some(_),
                ..
            },
        ) => {
            if !shown.open_errors.contains(call_id) {
                out.push(Opening::Failed(call_id.clone()));
            }
        }
        (Part::ToolOutput, Block::Tool { call, .. }) => {
            if !shown.open_tools.contains(&call.id) {
                out.push(Opening::Tool(call.id.clone()));
            }
            if let Some(output) = &call.output
                && !shown.all_output.contains(&call.id)
                && past_preview(&output.text, query, found.occurrence)
            {
                out.push(Opening::AllOutput(call.id.clone()));
            }
        }
        _ => {}
    }
    out
}

/// What opens a card, its earlier steps or a fold so block `ix` draws in its run of work. Each step lays the runs out
/// again, since a card's folds have rows only once it is open.
fn work_openings(shown: &Shown, ix: usize) -> Vec<Opening> {
    let mut out = Vec::new();
    if !shown.folds.get(ix).is_some_and(|place| place.hidden) {
        return out;
    }
    let mut open = shown.fold_open.clone();
    let mut all = shown.fold_all.clone();
    let mut places = shown.folds.to_vec();
    // A closed card, then its earlier steps or a fold in it: three steps at most.
    for _ in 0..3 {
        if !places.get(ix).is_some_and(|place| place.hidden) {
            break;
        }
        let Some(card) = (0..=ix)
            .rev()
            .take_while(|&at| code_folds::in_run(&shown.blocks[at]))
            .find(|&at| places[at].header.is_some())
        else {
            break;
        };
        let head = places[card].header.as_ref().map(|head| (head.key, head.open));
        let fold = (card..=ix)
            .rev()
            .find_map(|at| places[at].fold.as_ref().map(|fold| (fold.key, fold.open)));
        let opening = match (head, fold, places[card].earlier) {
            (Some((key, false)), _, _) => Opening::Fold(key),
            (_, Some((key, false)), _) => Opening::Fold(key),
            (_, _, Some((key, _))) if !all.contains(&key) => Opening::Earlier(key),
            _ => break,
        };
        match &opening {
            Opening::Fold(key) => {
                open.insert(*key, true);
            }
            Opening::Earlier(key) => {
                all.insert(*key);
            }
            _ => {}
        }
        out.push(opening);
        places = code_folds::layout(shown.blocks, shown.starts, &open, &all);
    }
    out
}

/// Whether the `occurrence`th match in a tool's output sits in the lines its row leaves out ("Show all N lines").
pub(super) fn past_preview(text: &str, query: &Query, occurrence: usize) -> bool {
    let preview = tool_rows::preview_output(text);
    if preview.more == 0 {
        return false;
    }
    let Some(range) = query.ranges(text).get(occurrence).cloned() else {
        return false;
    };
    let tail_start = text.trim_end_matches('\n').len() - preview.tail.len();
    range.end > preview.head.len() && range.start < tail_start
}

/// The text a tool row's output draws: the whole output, or its first and last lines around a line saying how many
/// are left out (`tool_body.rs`), with `marks` (ranges of `text`) moved to where they draw. Marks in the lines left out
/// are dropped.
pub(super) fn drawn_output<T>(
    text: &str,
    all: bool,
    marks: Vec<(Range<usize>, T)>,
) -> (String, Vec<(Range<usize>, T)>) {
    let trimmed = text.trim_end_matches('\n');
    let preview = tool_rows::preview_output(text);
    if all || preview.more == 0 {
        let marks = marks
            .into_iter()
            .filter(|(range, _)| range.end <= trimmed.len())
            .collect();
        return (trimmed.to_string(), marks);
    }
    let label = tool_rows::more_lines_label(preview.more);
    let shown = format!("{}\n{}\n{}", preview.head, label, preview.tail);
    let tail_from = trimmed.len() - preview.tail.len();
    let tail_to = preview.head.len() + 1 + label.len() + 1;
    let marks = marks
        .into_iter()
        .filter_map(|(range, style)| {
            if range.end <= preview.head.len() {
                Some((range, style))
            } else if range.start >= tail_from && range.end <= trimmed.len() {
                Some((
                    range.start - tail_from + tail_to..range.end - tail_from + tail_to,
                    style,
                ))
            } else {
                None
            }
        })
        .collect();
    (shown, marks)
}

impl CodeView {
    /// Show `found`: close what find opened for the match before (where it is still open), open what hides this one,
    /// and lay the transcript out again. The reveal loop then scrolls to it.
    pub(super) fn reveal_match(&mut self, found: FindMatch) {
        let mut changed = self.undo_find_openings();
        if changed {
            self.relayout();
        }
        let openings = openings(&Shown::of(self), found, self.find.query());
        let mut open = Open::of(self);
        for opening in &openings {
            changed |= open.set(opening, true);
        }
        if changed {
            self.relayout();
            self.list.remeasure_items(0..self.blocks.len());
        }
        self.find.opened = openings;
    }

    /// Close what find opened, where it is still open. True when anything closed; the caller lays out again.
    pub(super) fn undo_find_openings(&mut self) -> bool {
        let opened = std::mem::take(&mut self.find.opened);
        let mut open = Open::of(self);
        let mut changed = false;
        for opening in opened.iter().rev() {
            changed |= open.set(opening, false);
        }
        changed
    }
}

#[cfg(test)]
#[path = "find_reveal_tests.rs"]
mod tests;
