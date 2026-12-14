//! A Code session's runs of work, folded as the Nexus app's timeline folds them (`work-run.tsx`). The rule is
//! `nexus_workbench::work_folds`: the calls between two answers share a card headed by what they did ("Explored 6
//! files, ran 2 commands"). Cards start closed until the person opens them, including while work runs.
//! Beside a step that matters (an edit, a sub-agent, a plan), four or more routine steps fold into
//! one row. A card past 40 parts offers "Show N earlier steps". A thought reads "Thought for 14 s" and opens to its
//! text.
//!
//! The transcript is a list with one item per block, so a card's header and a fold's row draw on their first block's
//! item, and a closed card's other blocks draw nothing.
//!
//! The layout rules are `sessions::code_folds`, the rows' drawing `ui::fold_rows`; here the Code view lays its blocks
//! out and the workspace answers the clicks.

use gpui_kit::prelude::*;
use gpui_kit::*;

pub(super) use crate::ui::fold_rows::{INDENT, earlier_row, thought_body, thought_box, thought_head};
pub use nexus_desktop_sessions::code_folds::{
    Head, Key, Moving, Place, changed_indices, event_seq, fold_keys, head_row, in_run, layout, stable_key,
};

use super::code_view::CodeView;
use super::{View, Workspace};
use crate::palette::Palette;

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

impl Workspace {
    /// Open or close the card or fold `key`, now `open` or closed.
    fn toggle_fold(&mut self, key: Key, open: bool, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view {
            view.fold_open.insert(key, !open);
            view.relayout();
            cx.notify();
        }
    }

    fn show_earlier(&mut self, key: i64, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view {
            view.fold_all.insert(key);
            view.relayout();
            cx.notify();
        }
    }

    fn toggle_thought(&mut self, ix: usize, key: i64, cx: &mut Context<Self>) {
        if let View::Code(view) = &mut self.view {
            if !view.thoughts_open.remove(&key) {
                view.thoughts_open.insert(key);
            }
            view.list.remeasure_items(ix..ix + 1);
            cx.notify();
        }
    }

    /// What block `ix` draws above its own row: its card's header, "Show N earlier steps", its fold's row.
    pub(super) fn fold_lead(&self, place: &Place, palette: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut lead = Vec::new();
        if let Some(head) = &place.header {
            lead.push(self.head_row("card", head, 0, palette, cx));
        }
        if let Some((key, steps)) = place.earlier {
            lead.push(
                earlier_row("earlier", key, steps, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_earlier(key, cx)))
                    .into_any_element(),
            );
        }
        if let Some(head) = &place.fold {
            lead.push(self.head_row("fold", head, 1, palette, cx));
        }
        lead
    }

    /// A card's header or a fold's row: a chevron, what its steps did, its facts. A click opens or closes it.
    fn head_row(
        &self,
        kind: &'static str,
        head: &Head,
        depth: u8,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, open) = (head.key, head.open);
        head_row(kind, head, depth, palette)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(key, open, cx)))
            .into_any_element()
    }

    /// A thought (`ThinkingRow`): "Thought for 14 s", opening to its text.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn thought_row(
        &self,
        ix: usize,
        key: i64,
        text: &str,
        ms: Option<u64>,
        open: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Find's marks, as a message's are.
        let marks = match &self.view {
            View::Code(view) if open => view.find_marks_in(ix, super::code_find::Part::Thinking, text),
            _ => Vec::new(),
        };
        let body = if marks.is_empty() {
            thought_body(text, palette)
        } else {
            thought_box(palette).child(StyledText::new(text.to_string()).with_highlights(marks))
        };
        gpui_kit::component::v_flex()
            .w_full()
            .child(
                thought_head("thought", key as u64, ms, open, palette)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_thought(ix, key, cx))),
            )
            // The text unfolds and folds over `COLLAPSE`, as the chevron turns (`motion/reveal.rs`).
            .child(crate::motion::reveal(
                ("thought-body", key as u64),
                open,
                Some(body.into_any_element()),
            ))
            .into_any_element()
    }
}
