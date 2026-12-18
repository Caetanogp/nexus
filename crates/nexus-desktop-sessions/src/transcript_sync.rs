//! Diffing a Code session's block list across refreshes without disturbing unchanged rows.
//!
//! Background subagents insert [`Block::Inside`] items into the middle of `blocks`, shifting the flat index of every
//! later block even while the subagent row is collapsed. Matching blocks by their originating event (`starts`) lets
//! `CodeView::set` splice at each actual insertion point, keep cached `TextViewState` entities alive, and avoid
//! remeasuring unrelated user or work-fold rows.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::answer_links;
use crate::code::Block;

/// Stable identity of one block across mid-list insertions and older-page prepends.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BlockKey {
    /// A block originating from event `seq`, discriminated by kind when one event emits two blocks
    /// (for example, `TurnEnd` with an error emits both `Turn` and `Error` at the same `seq`).
    Event { seq: i64, kind: BlockKind },
    /// A page card linked or written in a turn (multiple linked pages can share one text block's `seq`).
    Page { start: i64, page_id: String },
    /// A setup script row, stable by its setup id.
    Setup(String),
    /// An approval prompt, stable by its request id.
    Approval(String),
    /// Synthetic end marker for subagent `call_id` (`starts` entry is `i64::MAX`).
    AgentEnd(String),
    /// Synthetic trailing plan summary (`starts` entry is `i64::MAX`).
    Plan,
    /// An agent inbox message, stable by its inbox id as it moves from the pinned end to where it was delivered.
    Inbox(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockKind {
    User,
    Turn,
    Text,
    Thinking,
    Tool,
    Agent,
    Error,
    Omitted,
    Notice,
    Voice,
    Queued,
}

/// One operation to apply to `GPUI`'s `ListState`, in order, to move from `old` to `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListEdit {
    Remeasure(Range<usize>),
    Splice { range: Range<usize>, count: usize },
}

/// How `retain_texts` handles one slot of the new `blocks` slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMatch {
    /// Reuse `cached[old_ix]` untouched: same event and identical Markdown.
    Keep(usize),
    /// Reuse `cached[old_ix]` and call `set_text`: same event, Markdown changed.
    Update(usize),
    /// No reusable entity: create lazily when the virtual list renders this row.
    Fresh,
}

pub fn block_key(block: &Block, seq: i64) -> BlockKey {
    match block.inner() {
        Block::Setup(row) => BlockKey::Setup(row.id.clone()),
        Block::User { .. } => BlockKey::Event {
            seq,
            kind: BlockKind::User,
        },
        Block::Turn { .. } => BlockKey::Event {
            seq,
            kind: BlockKind::Turn,
        },
        Block::Text(_) => BlockKey::Event {
            seq,
            kind: BlockKind::Text,
        },
        Block::Thinking(..) => BlockKey::Event {
            seq,
            kind: BlockKind::Thinking,
        },
        Block::Tool { .. } => BlockKey::Event {
            seq,
            kind: BlockKind::Tool,
        },
        Block::Agent(_) => BlockKey::Event {
            seq,
            kind: BlockKind::Agent,
        },
        Block::AgentEnd(end) => BlockKey::AgentEnd(end.call_id.clone()),
        Block::Page { page_id, .. } => BlockKey::Page {
            start: seq,
            page_id: page_id.clone(),
        },
        Block::Approval { request_id, .. } => BlockKey::Approval(request_id.clone()),
        Block::Error(..) => BlockKey::Event {
            seq,
            kind: BlockKind::Error,
        },
        Block::Omitted => BlockKey::Event {
            seq,
            kind: BlockKind::Omitted,
        },
        Block::Notice(_) | Block::Watched(_) | Block::KindedNotice { .. } | Block::AccountMove { .. } => BlockKey::Event {
            seq,
            kind: BlockKind::Notice,
        },
        Block::Voice(_) => BlockKey::Event {
            seq,
            kind: BlockKind::Voice,
        },
        Block::Queued { .. } => BlockKey::Event {
            seq,
            kind: BlockKind::Queued,
        },
        Block::Plan(_) => BlockKey::Plan,
        Block::Inbox(message) => BlockKey::Inbox(message.inbox_id),
        Block::Inside { .. } => unreachable!("Block::inner unwraps Block::Inside"),
    }
}

/// Combined `ListState` edits and dirty user answer-link rows computed from one block alignment pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePlan {
    pub edits: Vec<ListEdit>,
    pub changed_answer_rows: Vec<usize>,
}

/// Stable GPUI element id for a rendered transcript row so stateful children (such as an in-flight
/// `motion::reveal` collapse animation) follow their block across mid-list subagent insertions.
/// The tail (no block: the working line, the crew line) keeps one id as blocks land above it, so its spinners and
/// tweens keep their state instead of restarting on every new event.
pub fn row_element_id(block: Option<&Block>, seq: Option<i64>, ix: usize) -> (&'static str, u64) {
    let Some(block) = block else {
        return ("code-row-tail", 0);
    };
    let Some(seq) = seq else {
        return ("code-row", ix as u64);
    };
    let seq = seq as u64;
    match block.inner() {
        Block::Tool { .. } => ("code-row-tool", seq),
        Block::Thinking(..) => ("code-row-thinking", seq),
        Block::Agent(_) => ("code-row-agent", seq),
        Block::User { .. } => ("code-row-user", seq),
        Block::Text(_) => ("code-row-text", seq),
        Block::Turn { .. } => ("code-row-turn", seq),
        Block::Error(..) => ("code-row-error", seq),
        Block::Notice(_) | Block::Watched(_) | Block::KindedNotice { .. } | Block::AccountMove { .. } => {
            ("code-row-notice", seq)
        }
        Block::Voice(_) => ("code-row-voice", seq),
        Block::Queued { .. } => ("code-row-queued", seq),
        Block::Inbox(message) => ("code-row-inbox", message.inbox_id as u64),
        Block::Setup(_)
        | Block::AgentEnd(_)
        | Block::Page { .. }
        | Block::Approval { .. }
        | Block::Omitted
        | Block::Plan(_) => ("code-row", ix as u64),
        Block::Inside { .. } => unreachable!("Block::inner unwraps Block::Inside"),
    }
}

struct Alignment {
    edits: Vec<ListEdit>,
    gap_pairs: Vec<(usize, usize)>,
    anchors: Vec<(usize, usize)>,
}

/// Plan minimal `ListState` edits and the pre-existing `Block::User` rows whose answer-links set changed,
/// using one alignment pass so unchanged turns never re-scan Markdown with regexes.
pub fn plan_updates(old_blocks: &[Block], old_starts: &[i64], new_blocks: &[Block], new_starts: &[i64]) -> UpdatePlan {
    let alignment = align_blocks(old_blocks, old_starts, new_blocks, new_starts);
    let changed_answer_rows = changed_answer_rows_for_anchors(old_blocks, new_blocks, &alignment.anchors);
    UpdatePlan {
        edits: alignment.edits,
        changed_answer_rows,
    }
}

#[cfg(test)]
pub fn plan_list_edits(
    old_blocks: &[Block],
    old_starts: &[i64],
    new_blocks: &[Block],
    new_starts: &[i64],
) -> Vec<ListEdit> {
    align_blocks(old_blocks, old_starts, new_blocks, new_starts).edits
}

fn align_blocks(old_blocks: &[Block], old_starts: &[i64], new_blocks: &[Block], new_starts: &[i64]) -> Alignment {
    let old_keys: Vec<BlockKey> = old_blocks
        .iter()
        .enumerate()
        .map(|(ix, block)| block_key(block, old_starts.get(ix).copied().unwrap_or(i64::MAX)))
        .collect();
    let new_keys: Vec<BlockKey> = new_blocks
        .iter()
        .enumerate()
        .map(|(ix, block)| block_key(block, new_starts.get(ix).copied().unwrap_or(i64::MAX)))
        .collect();

    let anchors = unique_lis_anchors(&old_keys, &new_keys);

    let mut edits = Vec::new();
    let mut gap_pairs = Vec::new();
    let mut old_cursor = 0usize;
    let mut new_cursor = 0usize;
    let mut list_cursor = 0usize;

    for &(old_ix, new_ix) in &anchors {
        emit_gap(
            &mut edits,
            &mut gap_pairs,
            &mut list_cursor,
            old_cursor..old_ix,
            new_cursor..new_ix,
        );
        // Row 0 carries 28 px top padding while later rows carry 14 px, so a block moving into or out of
        // index 0 must be remeasured even when its content did not change.
        if old_blocks[old_ix] != new_blocks[new_ix] || (old_ix == 0) != (new_ix == 0) {
            push_remeasure(&mut edits, list_cursor..list_cursor + 1);
        }
        old_cursor = old_ix + 1;
        new_cursor = new_ix + 1;
        list_cursor += 1;
    }

    emit_gap(
        &mut edits,
        &mut gap_pairs,
        &mut list_cursor,
        old_cursor..old_blocks.len(),
        new_cursor..new_blocks.len(),
    );
    Alignment {
        edits,
        gap_pairs,
        anchors,
    }
}

/// Match each new `Block::Text` to a previously cached `TextViewState` by its originating event `seq`, falling back
/// to in-place gap pairing when an older page merges earlier events into a leading text block and shifts its `seq`.
pub fn plan_text_retention(
    old_blocks: &[Block],
    old_starts: &[i64],
    has_cached: impl Fn(usize) -> bool,
    new_blocks: &[Block],
    new_starts: &[i64],
) -> Vec<TextMatch> {
    // Only cached visible rows enter the lookup map, so this stays proportional to visible text blocks.
    let mut cached_by_seq: HashMap<i64, Option<usize>> = HashMap::new();
    for (ix, block) in old_blocks.iter().enumerate() {
        if !has_cached(ix) || !matches!(block.inner(), Block::Text(_)) {
            continue;
        }
        let seq = old_starts.get(ix).copied().unwrap_or(i64::MAX);
        if seq == i64::MAX {
            continue;
        }
        cached_by_seq
            .entry(seq)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(ix));
    }

    let mut claimed = vec![false; old_blocks.len()];
    let mut plan = Vec::with_capacity(new_blocks.len());
    let mut unmatched_text = false;
    for (ix, block) in new_blocks.iter().enumerate() {
        let Block::Text(markdown) = block.inner() else {
            plan.push(TextMatch::Fresh);
            continue;
        };
        let seq = new_starts.get(ix).copied().unwrap_or(i64::MAX);
        let matched = cached_by_seq
            .get_mut(&seq)
            .and_then(Option::take)
            .map(|old_ix| {
                claimed[old_ix] = true;
                match old_blocks[old_ix].inner() {
                    Block::Text(old) if old == markdown => TextMatch::Keep(old_ix),
                    _ => TextMatch::Update(old_ix),
                }
            })
            .unwrap_or_else(|| {
                unmatched_text = true;
                TextMatch::Fresh
            });
        plan.push(matched);
    }

    // If any new Text missed by exact seq (e.g., an older page merged into a leading text block and moved its
    // start seq earlier), reuse the cached Text paired with it in the same unmatched alignment gap.
    if unmatched_text && claimed.iter().enumerate().any(|(ix, &used)| !used && has_cached(ix)) {
        let gap_pairs = align_blocks(old_blocks, old_starts, new_blocks, new_starts).gap_pairs;
        for (old_ix, new_ix) in gap_pairs {
            if plan[new_ix] != TextMatch::Fresh || claimed[old_ix] || !has_cached(old_ix) {
                continue;
            }
            if let (Block::Text(old_md), Block::Text(new_md)) = (old_blocks[old_ix].inner(), new_blocks[new_ix].inner())
            {
                claimed[old_ix] = true;
                plan[new_ix] = if old_md == new_md {
                    TextMatch::Keep(old_ix)
                } else {
                    TextMatch::Update(old_ix)
                };
            }
        }
    }

    plan
}

/// Whether a top-level block is read by [`answer_links::answer_of`]. Nested `Block::Inside` and `Block::Agent`
/// rows never affect answer links, so subagent progress updates skip regex scanning completely.
fn affects_answer_links(block: &Block) -> bool {
    matches!(
        block,
        Block::User { .. } | Block::Turn { .. } | Block::Page { .. } | Block::Text(_)
    )
}

fn mark_owning_users(blocks: &[Block], range: Range<usize>, dirty: &mut HashSet<i64>) {
    for ix in range {
        let block = &blocks[ix];
        if !affects_answer_links(block) {
            continue;
        }
        if let Block::User { seq, .. } = block {
            dirty.insert(*seq);
            // Adding or removing a user message can split or merge the preceding user's answer span.
            if let Some(prev) = blocks[..ix].iter().rev().find_map(|b| match b {
                Block::User { seq, .. } => Some(*seq),
                _ => None,
            }) {
                dirty.insert(prev);
            }
        } else if let Some(owner) = blocks[..ix].iter().rev().find_map(|b| match b {
            Block::User { seq, .. } => Some(*seq),
            _ => None,
        }) {
            dirty.insert(owner);
        }
    }
}

/// Indices in `new_blocks` of pre-existing `Block::User` rows whose [`answer_links::Answer`] changed,
/// inspecting only user turns whose span overlaps a changed answer-relevant block.
fn changed_answer_rows_for_anchors(
    old_blocks: &[Block],
    new_blocks: &[Block],
    anchors: &[(usize, usize)],
) -> Vec<usize> {
    let mut dirty_users: HashSet<i64> = HashSet::new();
    let mut old_cursor = 0usize;
    let mut new_cursor = 0usize;

    for &(old_ix, new_ix) in anchors {
        mark_owning_users(old_blocks, old_cursor..old_ix, &mut dirty_users);
        mark_owning_users(new_blocks, new_cursor..new_ix, &mut dirty_users);
        if old_blocks[old_ix] != new_blocks[new_ix] {
            mark_owning_users(old_blocks, old_ix..old_ix + 1, &mut dirty_users);
            mark_owning_users(new_blocks, new_ix..new_ix + 1, &mut dirty_users);
        }
        old_cursor = old_ix + 1;
        new_cursor = new_ix + 1;
    }
    mark_owning_users(old_blocks, old_cursor..old_blocks.len(), &mut dirty_users);
    mark_owning_users(new_blocks, new_cursor..new_blocks.len(), &mut dirty_users);

    if dirty_users.is_empty() {
        return Vec::new();
    }

    let old_user_ix: HashMap<i64, usize> = old_blocks
        .iter()
        .enumerate()
        .filter_map(|(ix, block)| match block {
            Block::User { seq, .. } if dirty_users.contains(seq) => Some((*seq, ix)),
            _ => None,
        })
        .collect();

    new_blocks
        .iter()
        .enumerate()
        .filter_map(|(new_ix, block)| match block {
            Block::User { seq, .. } => {
                let &old_ix = old_user_ix.get(seq)?;
                (answer_links::answer_of(old_blocks, old_ix) != answer_links::answer_of(new_blocks, new_ix))
                    .then_some(new_ix)
            }
            _ => None,
        })
        .collect()
}

/// Emit edits for an unmatched gap replacing `old_range` with `new_range` at `list_cursor`, recording in-place
/// `(old_ix, new_ix)` pairings. When prepending at index 0 (`old_range.start == 0 && new_range.start == 0` with
/// growth), align the trailing boundary items so an older page merging into the first block splices above it.
fn emit_gap(
    edits: &mut Vec<ListEdit>,
    gap_pairs: &mut Vec<(usize, usize)>,
    list_cursor: &mut usize,
    old_range: Range<usize>,
    new_range: Range<usize>,
) {
    let old_len = old_range.len();
    let new_len = new_range.len();
    if old_range.start == 0 && new_range.start == 0 && old_len > 0 && new_len > old_len {
        let prepended = new_len - old_len;
        edits.push(ListEdit::Splice {
            range: 0..0,
            count: prepended,
        });
        push_remeasure(edits, prepended..new_len);
        for offset in 0..old_len {
            gap_pairs.push((old_range.start + offset, new_range.start + prepended + offset));
        }
        *list_cursor += new_len;
        return;
    }

    let in_place = old_len.min(new_len);
    if in_place > 0 {
        push_remeasure(edits, *list_cursor..*list_cursor + in_place);
        for offset in 0..in_place {
            gap_pairs.push((old_range.start + offset, new_range.start + offset));
        }
    }
    let rem_old = old_len - in_place;
    let rem_new = new_len - in_place;
    if rem_old > 0 || rem_new > 0 {
        edits.push(ListEdit::Splice {
            range: *list_cursor + in_place..*list_cursor + old_len,
            count: rem_new,
        });
    }
    *list_cursor += new_len;
}

fn push_remeasure(edits: &mut Vec<ListEdit>, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    if let Some(ListEdit::Remeasure(last)) = edits.last_mut()
        && last.end == range.start
    {
        last.end = range.end;
        return;
    }
    edits.push(ListEdit::Remeasure(range));
}

/// Longest order-preserving match of keys that appear once in `old_keys` and once in `new_keys`.
fn unique_lis_anchors(old_keys: &[BlockKey], new_keys: &[BlockKey]) -> Vec<(usize, usize)> {
    let mut old_counts: HashMap<&BlockKey, usize> = HashMap::with_capacity(old_keys.len());
    for key in old_keys {
        *old_counts.entry(key).or_insert(0) += 1;
    }
    let mut new_pos: HashMap<&BlockKey, Option<usize>> = HashMap::with_capacity(new_keys.len());
    for (ix, key) in new_keys.iter().enumerate() {
        new_pos.entry(key).and_modify(|slot| *slot = None).or_insert(Some(ix));
    }

    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (old_ix, key) in old_keys.iter().enumerate() {
        if old_counts.get(key) != Some(&1) {
            continue;
        }
        if let Some(&Some(new_ix)) = new_pos.get(key) {
            pairs.push((old_ix, new_ix));
        }
    }
    if pairs.is_empty() {
        return Vec::new();
    }

    // Standard patience-sort LIS on `new_ix`: O(n) when monotonic (the common case), O(n log n) with moves.
    let mut tails: Vec<usize> = Vec::with_capacity(pairs.len());
    let mut prev: Vec<Option<usize>> = vec![None; pairs.len()];
    for (idx, &(_, new_ix)) in pairs.iter().enumerate() {
        let pos = tails.partition_point(|&tail_idx| pairs[tail_idx].1 < new_ix);
        if pos > 0 {
            prev[idx] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(idx);
        } else {
            tails[pos] = idx;
        }
    }

    let mut out = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(idx) = cur {
        out.push(pairs[idx]);
        cur = prev[idx];
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::{AgentEnd, AgentRow};
    use nexus_workbench::event::TurnStatus;
    use serde_json::json;

    #[derive(Debug, Clone, PartialEq)]
    struct SimItem {
        key: Option<BlockKey>,
        measured: bool,
    }

    /// Minimal `ListState` model matching `vendor/gpui-pre/src/elements/list.rs`'s `remeasure_items` and `splice`.
    fn apply_edits(
        old_blocks: &[Block],
        old_starts: &[i64],
        edits: &[ListEdit],
        anchor: &mut (usize, f32),
    ) -> Vec<SimItem> {
        let mut items: Vec<SimItem> = old_blocks
            .iter()
            .enumerate()
            .map(|(ix, block)| SimItem {
                key: Some(block_key(block, old_starts[ix])),
                measured: true,
            })
            .collect();
        for edit in edits {
            match edit {
                ListEdit::Remeasure(range) => {
                    for item in &mut items[range.clone()] {
                        item.measured = false;
                    }
                }
                ListEdit::Splice { range, count } => {
                    items.splice(
                        range.clone(),
                        std::iter::repeat_n(
                            SimItem {
                                key: None,
                                measured: false,
                            },
                            *count,
                        ),
                    );
                    if range.contains(&anchor.0) {
                        *anchor = (range.start, 0.);
                    } else if range.end <= anchor.0 {
                        anchor.0 = anchor.0 - range.len() + count;
                    }
                }
            }
        }
        items
    }

    fn user(seq: i64) -> Block {
        Block::User {
            seq,
            at: 0,
            text: format!("user {seq}"),
            from: None,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    fn agent(call_id: &str, activity: Option<&str>, steps: u64) -> Block {
        let mut row = AgentRow::of(call_id, &json!({"description": call_id}), None);
        row.activity = activity.map(str::to_string);
        row.steps = steps;
        Block::Agent(Box::new(row))
    }

    fn agent_end(call_id: &str, running: bool, empty: bool) -> Block {
        Block::Inside {
            path: vec![call_id.into()],
            block: Box::new(Block::AgentEnd(Box::new(AgentEnd {
                call_id: call_id.into(),
                running,
                empty,
                outcome: None,
            }))),
        }
    }

    fn inside_tool(call_id: &str, tool_id: &str) -> Block {
        Block::Inside {
            path: vec![call_id.into()],
            block: Box::new(Block::Tool {
                call_id: tool_id.into(),
                name: "Read".into(),
                summary: format!("src/{tool_id}.rs"),
                error: None,
                edit: None,
                images: Vec::new(),
                call: Default::default(),
            }),
        }
    }

    #[test]
    fn two_subagents_updating_in_one_read_splice_separately_and_keep_middle_anchor() {
        let old_blocks = vec![
            user(1),
            agent("a1", Some("Read x.rs"), 1),
            inside_tool("a1", "t1"),
            agent_end("a1", true, false),
            Block::Text("middle answer".into()),
            agent("a2", Some("Search y"), 1),
            inside_tool("a2", "t2"),
            agent_end("a2", true, false),
            Block::Text("tail answer".into()),
        ];
        let old_starts = vec![1, 2, 3, i64::MAX, 4, 5, 6, i64::MAX, 7];

        // Both a1 and a2 insert a new step in the same coalesced read.
        let new_blocks = vec![
            user(1),
            agent("a1", Some("Read z.rs"), 2),
            inside_tool("a1", "t1"),
            inside_tool("a1", "t3"),
            agent_end("a1", true, false),
            Block::Text("middle answer".into()),
            agent("a2", Some("Search w"), 2),
            inside_tool("a2", "t2"),
            inside_tool("a2", "t4"),
            agent_end("a2", true, false),
            Block::Text("tail answer".into()),
        ];
        let new_starts = vec![1, 2, 3, 8, i64::MAX, 4, 5, 6, 9, i64::MAX, 7];

        let edits = plan_list_edits(&old_blocks, &old_starts, &new_blocks, &new_starts);
        assert_eq!(
            edits,
            vec![
                ListEdit::Remeasure(1..2),
                ListEdit::Splice { range: 3..3, count: 1 },
                ListEdit::Remeasure(6..7),
                ListEdit::Splice { range: 8..8, count: 1 },
            ]
        );

        // Anchor on "middle answer" (old ix 4, offset 42.0) moves to new ix 5 with offset intact.
        let mut middle_anchor = (4, 42.);
        let sim = apply_edits(&old_blocks, &old_starts, &edits, &mut middle_anchor);
        assert_eq!(sim.len(), new_blocks.len());
        assert_eq!(middle_anchor, (5, 42.));
        assert!(sim[5].measured, "middle answer keeps its cached height");
        assert!(sim[10].measured, "tail answer keeps its cached height");

        // Anchor on "tail answer" (old ix 8, offset 17.0) moves to new ix 10 with offset intact.
        let mut tail_anchor = (8, 17.);
        apply_edits(&old_blocks, &old_starts, &edits, &mut tail_anchor);
        assert_eq!(tail_anchor, (10, 17.));
    }

    #[test]
    fn subagent_finishing_remeasures_in_place_without_splicing() {
        let old_blocks = vec![
            user(1),
            agent("a1", Some("Read a.rs"), 2),
            inside_tool("a1", "t1"),
            agent_end("a1", true, false),
            Block::Text("after".into()),
        ];
        let old_starts = vec![1, 2, 3, i64::MAX, 4];

        let mut done_row = AgentRow::of("a1", &json!({"description": "a1"}), None);
        done_row.status = nexus_workbench::crew_fold::AgentStatus::Done;
        done_row.steps = 2;
        let new_blocks = vec![
            user(1),
            Block::Agent(Box::new(done_row)),
            inside_tool("a1", "t1"),
            agent_end("a1", false, false),
            Block::Text("after".into()),
        ];

        let edits = plan_list_edits(&old_blocks, &old_starts, &new_blocks, &old_starts);
        assert_eq!(edits, vec![ListEdit::Remeasure(1..2), ListEdit::Remeasure(3..4)]);
    }

    #[test]
    fn text_retention_keeps_entities_across_mid_list_insertions() {
        let old_blocks = vec![
            agent("a1", None, 0),
            agent_end("a1", true, true),
            Block::Text("first".into()),
            Block::Text("second".into()),
        ];
        let old_starts = vec![1, i64::MAX, 2, 3];

        let new_blocks = vec![
            agent("a1", Some("Read x"), 1),
            inside_tool("a1", "t1"),
            agent_end("a1", true, false),
            Block::Text("first".into()),
            Block::Text("second\n\nmore".into()),
        ];
        let new_starts = vec![1, 4, i64::MAX, 2, 3];

        let plan = plan_text_retention(
            &old_blocks,
            &old_starts,
            |ix| matches!(ix, 2 | 3),
            &new_blocks,
            &new_starts,
        );
        assert_eq!(
            plan,
            vec![
                TextMatch::Fresh,
                TextMatch::Fresh,
                TextMatch::Fresh,
                TextMatch::Keep(2),
                TextMatch::Update(3),
            ]
        );
    }

    fn brute_force_changed_answer_rows(old_blocks: &[Block], new_blocks: &[Block]) -> Vec<usize> {
        let old_answers: HashMap<i64, answer_links::Answer> = old_blocks
            .iter()
            .enumerate()
            .filter_map(|(ix, block)| match block {
                Block::User { seq, .. } => Some((*seq, answer_links::answer_of(old_blocks, ix))),
                _ => None,
            })
            .collect();
        new_blocks
            .iter()
            .enumerate()
            .filter_map(|(ix, block)| match block {
                Block::User { seq, .. } => {
                    let old = old_answers.get(seq)?;
                    (answer_links::answer_of(new_blocks, ix) != *old).then_some(ix)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn subagent_steps_do_not_invalidate_user_answer_links() {
        let old_blocks = vec![
            user(1),
            agent("a1", None, 0),
            agent_end("a1", true, true),
            Block::Text("Working on it.".into()),
        ];
        let old_starts = vec![1, 2, i64::MAX, 3];
        let new_blocks = vec![
            user(1),
            agent("a1", Some("Read foo.rs"), 1),
            inside_tool("a1", "t1"),
            agent_end("a1", true, false),
            Block::Text("Working on it.".into()),
        ];
        let new_starts = vec![1, 2, 4, i64::MAX, 3];
        assert!(
            plan_updates(&old_blocks, &old_starts, &new_blocks, &new_starts)
                .changed_answer_rows
                .is_empty()
        );

        let mut with_turn = new_blocks.clone();
        with_turn.push(Block::Turn {
            seq: 9,
            at: 0,
            status: TurnStatus::Completed,
            duration_ms: 10,
            cost_usd: None,
            tokens: 0,
            model: None,
            agent: None,
            reverted: false,
        });
        let mut with_turn_starts = new_starts.clone();
        with_turn_starts.push(9);
        assert_eq!(
            plan_updates(&new_blocks, &new_starts, &with_turn, &with_turn_starts).changed_answer_rows,
            vec![0]
        );
    }

    #[test]
    fn scoped_changed_answer_rows_matches_brute_force_across_mutations() {
        let base_blocks = vec![
            user(1),
            Block::Text("Turn 1 [img](.nexus/artifacts/a.png)".into()),
            Block::Turn {
                seq: 3,
                at: 0,
                status: TurnStatus::Completed,
                duration_ms: 5,
                cost_usd: None,
                tokens: 0,
                model: None,
                agent: None,
                reverted: false,
            },
            user(10),
            Block::Text("Turn 2 start".into()),
        ];
        let base_starts = vec![1, 2, 3, 10, 11];

        // 1. Streaming a new artifact link into turn 2 flags only user 10.
        let mut streamed = base_blocks.clone();
        streamed[4] = Block::Text("Turn 2 start ![shot](.nexus/artifacts/b.png)".into());
        assert_eq!(
            plan_updates(&base_blocks, &base_starts, &streamed, &base_starts).changed_answer_rows,
            brute_force_changed_answer_rows(&base_blocks, &streamed)
        );
        assert_eq!(
            plan_updates(&base_blocks, &base_starts, &streamed, &base_starts).changed_answer_rows,
            vec![3]
        );

        // 2. Inserting a new user message before the media splits user 10's span.
        let mut split = streamed.clone();
        let mut split_starts = base_starts.clone();
        split.insert(4, user(12));
        split_starts.insert(4, 12);
        assert_eq!(
            plan_updates(&streamed, &base_starts, &split, &split_starts).changed_answer_rows,
            brute_force_changed_answer_rows(&streamed, &split)
        );
        assert_eq!(
            plan_updates(&streamed, &base_starts, &split, &split_starts).changed_answer_rows,
            vec![3]
        );

        // 3. Removing a TurnEnd from turn 1 flags user 1.
        let mut removed_turn = base_blocks.clone();
        let mut removed_starts = base_starts.clone();
        removed_turn.remove(2);
        removed_starts.remove(2);
        assert_eq!(
            plan_updates(&base_blocks, &base_starts, &removed_turn, &removed_starts).changed_answer_rows,
            brute_force_changed_answer_rows(&base_blocks, &removed_turn)
        );
        assert_eq!(
            plan_updates(&base_blocks, &base_starts, &removed_turn, &removed_starts).changed_answer_rows,
            vec![0]
        );
    }

    #[test]
    fn turn_and_error_sharing_a_seq_keep_distinct_keys_and_row_ids() {
        let turn = Block::Turn {
            seq: 5,
            at: 0,
            status: TurnStatus::Error,
            duration_ms: 0,
            cost_usd: None,
            tokens: 0,
            model: None,
            agent: None,
            reverted: false,
        };
        let err = Block::Error("failed".into(), None);
        assert_ne!(block_key(&turn, 5), block_key(&err, 5));
        assert_ne!(
            row_element_id(Some(&turn), Some(5), 0),
            row_element_id(Some(&err), Some(5), 1)
        );
    }

    #[test]
    fn the_tail_row_keeps_its_id_as_blocks_land_above_it() {
        // The tail is the row past the last block. A new event moves its index; its id, and so the crew line's
        // spinners under it, must stay.
        assert_eq!(row_element_id(None, None, 3), row_element_id(None, None, 4));
        assert_ne!(
            row_element_id(None, None, 3),
            row_element_id(Some(&Block::Omitted), None, 3)
        );
    }

    #[test]
    fn older_page_join_text_whose_start_moves_reuses_entity_and_splices_above() {
        // Case 1: Pre-spliced window (as CodeView::set produces after `above > 0`): old ix 1 (seq 41) merges into
        // new ix 1 (seq 40) inside a 1-to-1 gap between unchanged anchors.
        let prespliced_old = vec![user(38), Block::Text("part2\npart3".into()), user(43)];
        let prespliced_old_starts = vec![38, 41, 43];
        let new_blocks = vec![user(38), Block::Text("part1\npart2\npart3".into()), user(43)];
        let new_starts = vec![38, 40, 43];

        let plan = plan_text_retention(
            &prespliced_old,
            &prespliced_old_starts,
            |ix| ix == 1,
            &new_blocks,
            &new_starts,
        );
        assert_eq!(plan, vec![TextMatch::Fresh, TextMatch::Update(1), TextMatch::Fresh]);

        // Case 2: Direct leading prepend gap without pre-splicing: old ix 0 (seq 41) merges into new ix 2 (seq 40).
        let raw_old = vec![Block::Text("part2\npart3".into()), user(43)];
        let raw_old_starts = vec![41, 43];
        let raw_new = vec![
            user(38),
            inside_tool("a", "t0"),
            Block::Text("part1\npart2\npart3".into()),
            user(43),
        ];
        let raw_new_starts = vec![38, 39, 40, 43];

        let edits = plan_list_edits(&raw_old, &raw_old_starts, &raw_new, &raw_new_starts);
        assert_eq!(
            edits,
            vec![ListEdit::Splice { range: 0..0, count: 2 }, ListEdit::Remeasure(2..3),]
        );
        let mut join_anchor = (0, 15.);
        let sim = apply_edits(&raw_old, &raw_old_starts, &edits, &mut join_anchor);
        assert_eq!(sim.len(), raw_new.len());
        assert_eq!(join_anchor, (2, 15.));
        assert!(sim[3].measured, "anchor after join block stays measured");

        let raw_plan = plan_text_retention(&raw_old, &raw_old_starts, |ix| ix == 0, &raw_new, &raw_new_starts);
        assert_eq!(
            raw_plan,
            vec![
                TextMatch::Fresh,
                TextMatch::Fresh,
                TextMatch::Update(0),
                TextMatch::Fresh,
            ]
        );
    }

    #[test]
    fn first_row_shifting_down_is_remeasured_for_top_padding() {
        let old_blocks = vec![user(10), Block::Text("answer".into())];
        let old_starts = vec![10, 11];
        let new_blocks = vec![user(8), user(9), user(10), Block::Text("answer".into())];
        let new_starts = vec![8, 9, 10, 11];

        let edits = plan_list_edits(&old_blocks, &old_starts, &new_blocks, &new_starts);
        assert_eq!(
            edits,
            vec![ListEdit::Splice { range: 0..0, count: 2 }, ListEdit::Remeasure(2..3),]
        );
        let mut anchor = (1, 10.);
        let sim = apply_edits(&old_blocks, &old_starts, &edits, &mut anchor);
        assert_eq!(sim.len(), 4);
        assert_eq!(anchor, (3, 10.));
        assert!(!sim[2].measured, "old row 0 remeasures when its top padding drops");
        assert!(sim[3].measured, "rows below stay measured");
    }

    #[test]
    fn removal_moved_key_and_duplicate_keys_produce_valid_edits() {
        // Removal of middle block: splice deletes only the removed slot.
        let old_blocks = vec![user(1), Block::Text("drop".into()), user(3)];
        let old_starts = vec![1, 2, 3];
        let new_blocks = vec![user(1), user(3)];
        let new_starts = vec![1, 3];
        let edits = plan_list_edits(&old_blocks, &old_starts, &new_blocks, &new_starts);
        let mut anchor = (2, 8.);
        let sim = apply_edits(&old_blocks, &old_starts, &edits, &mut anchor);
        assert_eq!(sim.len(), 2);
        assert_eq!(anchor, (1, 8.));
        assert!(sim[0].measured && sim[1].measured);

        // Moved key (user 3 moves before user 2): LIS preserves the longer chain and edits cleanly to new_blocks.len().
        let old_moved = vec![user(1), user(2), user(3), user(4)];
        let old_moved_starts = vec![1, 2, 3, 4];
        let new_moved = vec![user(1), user(3), user(2), user(4)];
        let new_moved_starts = vec![1, 3, 2, 4];
        let edits = plan_list_edits(&old_moved, &old_moved_starts, &new_moved, &new_moved_starts);
        let mut tail_anchor = (3, 5.);
        let sim = apply_edits(&old_moved, &old_moved_starts, &edits, &mut tail_anchor);
        assert_eq!(sim.len(), 4);
        assert_eq!(tail_anchor, (3, 5.));

        // Duplicate synthetic keys (two blocks with the same key) fall outside unique LIS and still align cleanly.
        let old_dup = vec![user(1), Block::Omitted, Block::Omitted, user(4)];
        let old_dup_starts = vec![1, i64::MAX, i64::MAX, 4];
        let new_dup = vec![user(1), Block::Omitted, user(4)];
        let new_dup_starts = vec![1, i64::MAX, 4];
        let edits = plan_list_edits(&old_dup, &old_dup_starts, &new_dup, &new_dup_starts);
        let mut after_dup = (3, 12.);
        let sim = apply_edits(&old_dup, &old_dup_starts, &edits, &mut after_dup);
        assert_eq!(sim.len(), 3);
        assert_eq!(after_dup, (2, 12.));
        assert!(sim[0].measured && sim[2].measured);
    }
}
