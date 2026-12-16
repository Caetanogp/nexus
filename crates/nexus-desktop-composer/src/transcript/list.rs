//! The transcript as a list that lays out only the rows near the screen (`code_view.rs`'s `transcript_list`): one item
//! per block, then the tail, which the host draws. It follows the end while the end shows.

use gpui_kit::*;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_sessions::code_folds::{self, Place};
use nexus_desktop_ui::palette::Palette;

use super::TranscriptHost;
use crate::message_versions;

pub struct TranscriptList {
    pub list: ListState,
    /// The blocks and rows the list was last measured for: only the rows that changed are measured again.
    blocks: Vec<Block>,
    rows: Vec<Row>,
    /// The rows a card or fold just showed or hid, easing in or out.
    moving: code_folds::Moving,
    tail: u64,
    palette: Option<Palette>,
}

/// How a block's row draws: its place in its run of work, what the person opened in it, and whether its answer's text
/// view is made yet.
#[derive(Clone, PartialEq)]
struct Row {
    place: Place,
    open: (bool, bool),
    text: bool,
    /// What the host draws in it beyond the block ([`TranscriptHost::extra`]).
    extra: u64,
    /// Its place among an edited message's versions: hidden, dimmed, or a message with the switcher.
    version: message_versions::Row,
}

impl Default for TranscriptList {
    fn default() -> Self {
        let list = ListState::new(1, ListAlignment::Top, px(800.));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            blocks: Vec::new(),
            rows: Vec::new(),
            moving: Default::default(),
            tail: 0,
            palette: None,
        }
    }
}

impl TranscriptList {
    /// Whether the reader is at the end: a new row then scrolls into view.
    pub fn at_end(&self) -> bool {
        self.list.is_following_tail()
    }

    pub fn to_end(&self) {
        self.list.set_follow_mode(FollowMode::Tail);
    }

    /// The palette of the last [`sync`].
    pub fn palette(&self) -> Option<Palette> {
        self.palette
    }

    /// Row `ix`'s place in its run and among its message's versions; None for the tail.
    pub fn row(&self, ix: usize) -> Option<(&Place, message_versions::Row)> {
        self.rows.get(ix).map(|row| (&row.place, row.version))
    }

    /// Row `ix`'s rail depth while it eases in or out; None at rest.
    pub(super) fn moving(&self, ix: usize) -> Option<u8> {
        self.moving.depth(ix as i64)
    }

    fn take(&mut self, blocks: &[Block], rows: Vec<Row>, tail: u64) {
        let (old_len, new_len) = (self.blocks.len(), blocks.len());
        let same = |old: usize, new: usize| self.blocks[old] == blocks[new] && self.rows[old] == rows[new];
        let prefix = (0..old_len.min(new_len)).take_while(|&ix| same(ix, ix)).count();
        let suffix = (1..=(old_len - prefix).min(new_len - prefix))
            .take_while(|&back| same(old_len - back, new_len - back))
            .count();
        let rows_changed = prefix + suffix < old_len.max(new_len);
        if rows_changed {
            let (old_end, new_end) = (old_len - suffix, new_len - suffix);
            let in_place = (old_end - prefix).min(new_end - prefix);
            self.list.remeasure_items(prefix..prefix + in_place);
            self.list
                .splice(prefix + in_place..old_end, new_end - prefix - in_place);
            let old: Vec<Place> = self.rows.iter().map(|row| row.place.clone()).collect();
            let new: Vec<Place> = rows.iter().map(|row| row.place.clone()).collect();
            let old_starts: Vec<i64> = (0..old.len() as i64).collect();
            let new_starts: Vec<i64> = (0..new.len() as i64).collect();
            let old_keys = code_folds::fold_keys(&self.blocks, &old_starts);
            let new_keys = code_folds::fold_keys(blocks, &new_starts);
            self.moving.note(&old_keys, &old, &new_keys, &new);
            self.blocks = blocks.to_vec();
            self.rows = rows;
        }
        // The tail is one item after the rows: it is measured again whenever anything changed.
        if rows_changed || tail != self.tail {
            self.list.remeasure_items(blocks.len()..blocks.len() + 1);
            self.tail = tail;
        }
    }
}

/// Bring `host`'s list up to date with its blocks, their folds and the tail. `tail`: a number that changes when what
/// the host draws after the last block does.
pub fn sync<H: TranscriptHost>(host: &mut H, palette: Palette, tail: u64, cx: &App) {
    // A row whose version look changed differs from the one measured, so the list measures it again.
    let (blocks, state, _) = host.parts_mut();
    state.versions.relayout(blocks);
    let keys: Vec<i64> = (0..blocks.len() as i64).collect();
    let places = code_folds::layout(blocks, &keys, &state.folds, &state.all_folds);
    let rows = places
        .into_iter()
        .enumerate()
        .map(|(ix, place)| Row {
            place,
            open: open(host, ix),
            text: host.text(ix).is_some(),
            extra: host.extra(ix, cx),
            version: host.state().versions.row(ix),
        })
        .collect();
    let (blocks, _, list) = host.parts_mut();
    list.palette = Some(palette);
    list.take(blocks, rows, tail);
}

/// What the person opened in row `ix` (a thought, a tool's input or its whole output): it changes the row's height.
fn open<H: TranscriptHost>(host: &H, ix: usize) -> (bool, bool) {
    let state = host.state();
    match host.blocks()[ix].inner() {
        Block::Thinking(..) => (state.open.contains(&format!("thought-{ix}")), false),
        Block::Tool { call, .. } => (state.open.contains(&call.id), state.all_output.contains(&call.id)),
        _ => (false, false),
    }
}
