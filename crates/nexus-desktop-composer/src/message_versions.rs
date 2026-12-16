//! An edited message's versions in a transcript, shared by a session (`code_view.rs`), a side chat
//! (`side_chat/history.rs`) and the Gateway chat (`transcript.rs`, `chat_rewind.rs`), as Claude shows them: one
//! version at a time, the latest unless the person picks another with the switcher in the message's footer (‹ 2 / 2 ›).
//!
//! Which messages are versions comes from the events ([`nexus_desktop_sessions::code::versions`]), or in the Gateway chat from its
//! rewound marks ([`chat_groups`]). The latest version reads as the
//! conversation does, with the earlier ones and what answered them folded away above it. An earlier version shows in
//! the same place, read-only: its message, a note that a later version replaced it, and its turns, dimmed. Everything
//! after it, from the next version on, belongs to the later versions and folds away until the person goes back.
use std::collections::HashMap;
use std::ops::Range;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_ui::palette::Palette;
use nexus_desktop_ui::tokens;

/// Where a message stands among its versions: the switcher's numbers and where its arrows go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Switch {
    /// The message's first version (its event): what the version shown is kept by.
    pub key: i64,
    /// This one's place, from 0, among the `of` versions shown in the transcript.
    pub at: usize,
    pub of: usize,
    /// The version before this one and the one after it, by event.
    pub before: Option<i64>,
    pub after: Option<i64>,
}

/// How one row of the transcript draws, given the versions shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Row {
    /// It belongs to a version not shown: it takes no room.
    pub hidden: bool,
    /// It answered an earlier version shown read-only: it dims.
    pub dim: bool,
    /// The row is a message with versions: its footer has the switcher.
    pub switch: Option<Switch>,
    /// The row is an earlier version being read: the note and "Back to latest" go under it.
    pub earlier: bool,
}

/// A transcript's message versions: the groups the events make, which version of each the person shows, and each
/// block's row as last laid out.
#[derive(Debug, Default)]
pub struct Versions {
    groups: Vec<Vec<i64>>,
    /// The version shown, by its group's key, while it is not the latest.
    shown: HashMap<i64, i64>,
    rows: Vec<Row>,
    /// The person's newest message when the rows were last laid out: a message sent since goes back to the latest.
    newest: Option<i64>,
}

impl Versions {
    /// Block `ix`'s row; a row past the blocks (the tail) is plain.
    pub fn row(&self, ix: usize) -> Row {
        self.rows.get(ix).copied().unwrap_or_default()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Take the groups the events make now. A choice whose group is gone is forgotten.
    pub fn set_groups(&mut self, groups: Vec<Vec<i64>>) {
        self.shown
            .retain(|key, _| groups.iter().any(|group| group.first() == Some(key)));
        self.groups = groups;
    }

    /// Show version `seq` of the message whose first version is `key`. Its latest version is the default, so picking
    /// it forgets the choice, and a later edit then shows on its own.
    pub fn show(&mut self, key: i64, seq: i64) {
        let latest = self
            .groups
            .iter()
            .find(|group| group.first() == Some(&key))
            .and_then(|group| group.last());
        if latest == Some(&seq) {
            self.shown.remove(&key);
        } else {
            self.shown.insert(key, seq);
        }
    }

    /// "Back to latest": the message whose first version is `key` shows its latest version again.
    pub fn back(&mut self, key: i64) {
        self.shown.remove(&key);
    }

    /// Where the version of `key` that shows now is, by row: the place to scroll to after a switch.
    pub fn shown_row(&self, key: i64) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| !row.hidden && row.switch.is_some_and(|switch| switch.key == key))
    }

    /// Lay the rows out again for `blocks`, and return the rows they had before.
    pub fn relayout(&mut self, blocks: &[Block]) -> Vec<Row> {
        self.relayout_messages(blocks.len(), &person_messages(blocks))
    }

    /// Lay out `len` rows again, the person's messages at `messages` (by key, then row, oldest first), and return the
    /// rows before. A message the person sent since the last layout shows every message's latest version again: an
    /// earlier version hides everything after it, the new message among it.
    pub fn relayout_messages(&mut self, len: usize, messages: &[(i64, usize)]) -> Vec<Row> {
        let newest = messages.last().map(|(key, _)| *key);
        if self.newest.is_some() && newest != self.newest {
            self.shown.clear();
        }
        self.newest = newest;
        let at: HashMap<i64, usize> = messages.iter().copied().collect();
        std::mem::replace(&mut self.rows, layout_at(len, &at, &self.groups, &self.shown))
    }
}

/// The person's own messages in the conversation, not a sub-agent's or a linked session's: each one's event and row.
fn person_messages(blocks: &[Block]) -> Vec<(i64, usize)> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(ix, block)| match block {
            Block::User { seq, from: None, .. } => Some((*seq, ix)),
            _ => None,
        })
        .collect()
}

/// Each block's row, for message versions `groups` (by event, oldest first) and the version `shown` of each group by
/// its key (its first version), the latest where none is. A version not among `blocks` (a page not read yet, or a
/// message taken off the queue) does not count; a group with fewer than two left has no switcher.
#[cfg(test)]
pub fn layout(blocks: &[Block], groups: &[Vec<i64>], shown: &HashMap<i64, i64>) -> Vec<Row> {
    let messages: HashMap<i64, usize> = person_messages(blocks).into_iter().collect();
    layout_at(blocks.len(), &messages, groups, shown)
}

/// [`layout`] for `len` rows whose person's messages are at `messages` (by key).
fn layout_at(len: usize, messages: &HashMap<i64, usize>, groups: &[Vec<i64>], shown: &HashMap<i64, i64>) -> Vec<Row> {
    let mut rows = vec![Row::default(); len];
    for group in groups {
        let Some(&key) = group.first() else {
            continue;
        };
        let mut found: Vec<(usize, i64)> = group
            .iter()
            .filter_map(|seq| messages.get(seq).map(|ix| (*ix, *seq)))
            .collect();
        found.sort_unstable();
        if found.len() < 2 {
            continue;
        }
        let of = found.len();
        let latest = of - 1;
        let pick = shown
            .get(&key)
            .and_then(|seq| found.iter().position(|(_, at)| at == seq))
            .unwrap_or(latest);
        for (at, &(ix, _)) in found.iter().enumerate() {
            rows[ix].switch = Some(Switch {
                key,
                at,
                of,
                before: at.checked_sub(1).map(|before| found[before].1),
                after: found.get(at + 1).map(|after| after.1),
            });
        }
        let first = found[0].0;
        let start = found[pick].0;
        for row in &mut rows[first..start] {
            row.hidden = true;
        }
        if pick < latest {
            let end = found[pick + 1].0;
            rows[start].earlier = true;
            for row in &mut rows[start + 1..end] {
                row.dim = true;
            }
            // What follows belongs to the later versions.
            for row in &mut rows[end..] {
                row.hidden = true;
            }
        }
    }
    // A row that takes no room has no look either: an edit inside an earlier version hides rows that version dims.
    for row in &mut rows {
        if row.hidden {
            row.dim = false;
        }
    }
    rows
}

/// The open Gateway chat's message versions, by entry, from each entry's `(id, question, rewound)` in order. Gateway
/// keeps a rewound mark and no rewind events: a rewind goes back before a question, marking it and everything after
/// it, and an edit sends the new text after them. So a run of rewound entries that starts with a question, then the
/// next question not rewound, are one message's two versions. A version edited again inside a run reads as part of
/// the run's first version: the mark alone cannot tell it from a later question that the same rewind took back.
pub fn chat_groups(entries: impl IntoIterator<Item = (i64, bool, bool)>) -> Vec<Vec<i64>> {
    let mut groups = Vec::new();
    // The question the rewound run before it starts with, while that run waits for its next version.
    let mut open: Option<i64> = None;
    let mut in_run = false;
    for (id, question, rewound) in entries {
        if rewound {
            if !in_run {
                open = question.then_some(id);
            }
            in_run = true;
            continue;
        }
        in_run = false;
        let first = open.take();
        if question && let Some(first) = first {
            groups.push(vec![first, id]);
        }
    }
    groups
}

/// The rows whose look changed from `old` to `new`, as runs of indices into `new`. Rows match by `keys` (each row's
/// event), so rows that only moved, because blocks came or went above them, do not count.
pub fn changed(old_keys: &[i64], old: &[Row], new_keys: &[i64], new: &[Row]) -> Vec<Range<usize>> {
    // Two blocks can start at one event (an answer and its page card): the nth of them matches the nth.
    let keyed = |keys: &[i64]| -> Vec<(i64, usize)> {
        let mut seen: HashMap<i64, usize> = HashMap::new();
        keys.iter()
            .map(|key| {
                let nth = seen.entry(*key).or_default();
                *nth += 1;
                (*key, *nth)
            })
            .collect()
    };
    let before: HashMap<(i64, usize), Row> = keyed(old_keys).into_iter().zip(old.iter().copied()).collect();
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (ix, (key, row)) in keyed(new_keys).into_iter().zip(new).enumerate() {
        if before.get(&key).copied().unwrap_or_default() == *row {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.end == ix => run.end = ix + 1,
            _ => runs.push(ix..ix + 1),
        }
    }
    runs
}

/// The switcher's numbers: "2 / 3".
pub fn count_label(switch: Switch) -> String {
    format!("{} / {}", switch.at + 1, switch.of)
}

/// The note under an earlier version.
pub fn earlier_label(switch: Switch) -> String {
    format!("Replaced by version {}. This is read-only.", switch.at + 2)
}

/// What a click on the switcher or the note does, made by the view that owns the versions.
pub type Pick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// ‹ 2 / 2 › at the left of a message's footer. An arrow with nowhere to go fades. `pick` makes the click that shows
/// the version at an event.
pub fn switcher(name: &'static str, seq: i64, switch: Switch, palette: Palette, pick: impl Fn(i64) -> Pick) -> Div {
    let arrow = |id: &'static str, icon: Lucide, tip: &'static str, to: Option<i64>| {
        let button = div()
            .id((id, seq as u64))
            .size(px(24.))
            .rounded(px(tokens::radius::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .child(nexus_desktop_ui::buttons::glyph(icon, palette.faint));
        match to {
            Some(to) => button
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .active(|style| style.opacity(0.7))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_click(pick(to)),
            None => button.opacity(0.4),
        }
    };
    let (previous, next) = match name {
        "side" => ("side-version-previous", "side-version-next"),
        "chat" => ("chat-version-previous", "chat-version-next"),
        _ => ("version-previous", "version-next"),
    };
    h_flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .mr(px(4.))
        .child(arrow(previous, Lucide::ChevronLeft, "Previous version", switch.before))
        .child(
            div()
                .text_size(px(12.))
                .text_color(palette.muted)
                .whitespace_nowrap()
                .child(count_label(switch)),
        )
        .child(arrow(next, Lucide::ChevronRight, "Next version", switch.after))
}

/// The one-line note between an earlier version and its turns: which version replaced it, and "Back to latest".
pub fn earlier_note(id: &'static str, seq: i64, switch: Switch, palette: Palette, back: Pick) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .gap(px(8.))
        .py(px(6.))
        .pl(px(12.))
        .pr(px(6.))
        .rounded(px(tokens::radius::CARD))
        .border_1()
        .border_color(palette.border)
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(palette.muted)
        .child(div().flex_1().min_w(px(0.)).child(earlier_label(switch)))
        .child(
            div()
                .id((id, seq as u64))
                .flex_none()
                .h(px(24.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(tokens::radius::CONTROL))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
                .active(|style| style.opacity(0.7))
                .child("Back to latest")
                .on_click(back),
        )
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's `test` attribute would come in with it.
    use super::{Block, HashMap, Row, Versions, changed, chat_groups, count_label, earlier_label, layout};
    use nexus_workbench::event::TurnStatus;

    fn user(seq: i64, rewound: bool) -> Block {
        Block::User {
            seq,
            at: 0,
            text: format!("message {seq}"),
            from: None,
            rewound,
            images: 0,
            image_data: Vec::new(),
        }
    }

    fn turn(seq: i64, reverted: bool) -> Block {
        Block::Turn {
            seq,
            at: 0,
            status: TurnStatus::Completed,
            duration_ms: 0,
            cost_usd: None,
            tokens: 0,
            model: None,
            agent: None,
            reverted,
        }
    }

    /// Message 1 and its turn, message 3 edited into 7 (its first answer at 4-5), then 7's answer.
    fn edited() -> Vec<Block> {
        vec![
            user(1, false),
            turn(2, false),
            user(3, true),
            Block::Text("first answer".into()),
            turn(5, true),
            user(7, false),
            Block::Text("second answer".into()),
            turn(9, false),
        ]
    }

    fn hidden(rows: &[Row]) -> Vec<usize> {
        (0..rows.len()).filter(|ix| rows[*ix].hidden).collect()
    }

    fn dim(rows: &[Row]) -> Vec<usize> {
        (0..rows.len()).filter(|ix| rows[*ix].dim).collect()
    }

    #[test]
    fn the_latest_version_shows_and_the_earlier_one_folds_away() {
        let rows = layout(&edited(), &[vec![3, 7]], &HashMap::new());
        assert_eq!(hidden(&rows), vec![2, 3, 4]);
        assert!(dim(&rows).is_empty());
        let switch = rows[5].switch.unwrap();
        assert_eq!(
            (switch.at, switch.of, switch.before, switch.after),
            (1, 2, Some(3), None)
        );
        assert_eq!(count_label(switch), "2 / 2");
        assert!(!rows[5].earlier);
        assert_eq!(rows[0], Row::default());
    }

    #[test]
    fn an_earlier_version_shows_in_its_place_read_only() {
        let rows = layout(&edited(), &[vec![3, 7]], &HashMap::from([(3, 3)]));
        // Its message and its turn show, the turn dimmed; the later version and what follows it fold away.
        assert_eq!(hidden(&rows), vec![5, 6, 7]);
        assert_eq!(dim(&rows), vec![3, 4]);
        assert!(rows[2].earlier && !rows[2].dim);
        let switch = rows[2].switch.unwrap();
        assert_eq!(
            (switch.at, switch.of, switch.before, switch.after),
            (0, 2, None, Some(7))
        );
        assert_eq!(count_label(switch), "1 / 2");
        assert_eq!(earlier_label(switch), "Replaced by version 2. This is read-only.");
    }

    #[test]
    fn several_edits_count_n_of_m() {
        let blocks = vec![
            user(1, true),
            turn(2, true),
            user(4, true),
            turn(5, true),
            user(7, false),
            turn(8, false),
        ];
        let groups = [vec![1, 4, 7]];
        let rows = layout(&blocks, &groups, &HashMap::from([(1, 4)]));
        assert_eq!(hidden(&rows), vec![0, 1, 4, 5]);
        assert_eq!(dim(&rows), vec![3]);
        let switch = rows[2].switch.unwrap();
        assert_eq!(count_label(switch), "2 / 3");
        assert_eq!((switch.before, switch.after), (Some(1), Some(7)));
        assert_eq!(earlier_label(switch), "Replaced by version 3. This is read-only.");
    }

    #[test]
    fn a_rewound_message_with_no_later_version_stays_as_it_was() {
        let blocks = vec![user(1, false), turn(2, false), user(3, true), turn(4, true)];
        let rows = layout(&blocks, &[], &HashMap::new());
        assert!(rows.iter().all(|row| *row == Row::default()));
    }

    #[test]
    fn a_version_not_read_yet_leaves_no_switcher() {
        // The first version is on an older page: one version left shows as a plain message.
        let blocks = vec![user(7, false), turn(9, false)];
        let rows = layout(&blocks, &[vec![3, 7]], &HashMap::new());
        assert!(rows.iter().all(|row| *row == Row::default()));
    }

    #[test]
    fn an_edit_inside_an_earlier_version_keeps_its_own_switcher() {
        // 1 was edited into 9; inside version 1, message 3 had been edited into 5.
        let blocks = vec![
            user(1, true),
            user(3, true),
            turn(4, true),
            user(5, true),
            turn(6, true),
            user(9, false),
            turn(10, false),
        ];
        let groups = [vec![3, 5], vec![1, 9]];
        let rows = layout(&blocks, &groups, &HashMap::from([(1, 1)]));
        assert_eq!(hidden(&rows), vec![1, 2, 5, 6]);
        assert_eq!(dim(&rows), vec![3, 4]);
        assert_eq!(rows[3].switch.map(count_label).as_deref(), Some("2 / 2"));
    }

    #[test]
    fn picking_the_latest_forgets_the_choice_so_a_new_edit_shows() {
        let mut versions = Versions::default();
        versions.set_groups(vec![vec![3, 7]]);
        versions.show(3, 3);
        assert_eq!(versions.shown.get(&3), Some(&3));
        versions.show(3, 7);
        assert!(versions.shown.is_empty());
        versions.show(3, 3);
        versions.set_groups(vec![vec![1, 2]]);
        assert!(versions.shown.is_empty(), "a choice whose message is gone is forgotten");
    }

    #[test]
    fn back_to_latest_shows_the_latest_version_and_scrolls_to_it() {
        let mut versions = Versions::default();
        versions.set_groups(vec![vec![3, 7]]);
        versions.show(3, 3);
        versions.relayout(&edited());
        assert_eq!(versions.shown_row(3), Some(2));
        assert!(versions.row(2).earlier);
        versions.back(3);
        versions.relayout(&edited());
        assert_eq!(versions.shown_row(3), Some(5));
        assert!(!versions.row(5).earlier && versions.row(2).hidden);
        // The tail, past the blocks, is plain.
        assert_eq!(versions.row(99), Row::default());
    }

    #[test]
    fn a_message_sent_while_an_earlier_version_shows_goes_back_to_the_latest() {
        // Everything after an earlier version hides, so a new message would land out of sight.
        let mut versions = Versions::default();
        versions.set_groups(vec![vec![3, 7]]);
        versions.relayout(&edited());
        versions.show(3, 3);
        versions.relayout(&edited());
        assert!(versions.row(5).hidden);
        let mut blocks = edited();
        blocks.push(user(11, false));
        versions.relayout(&blocks);
        assert!(!versions.row(8).hidden && !versions.row(5).hidden);
        assert!(versions.row(2).hidden, "the earlier version folds away again");
    }

    #[test]
    fn an_older_page_landing_keeps_the_version_picked() {
        let mut versions = Versions::default();
        versions.set_groups(vec![vec![3, 7]]);
        versions.relayout(&edited());
        versions.show(3, 3);
        let mut blocks = vec![user(0, false)];
        blocks.extend(edited());
        versions.relayout(&blocks);
        assert!(versions.row(3).earlier);
    }

    #[test]
    fn a_gateway_edit_pairs_the_rewound_question_with_the_next_one() {
        // (id, question, rewound): q1 a1, then q2 and its answer rewound, then q2's new version and its answer.
        let entries = [
            (1, true, false),
            (2, false, false),
            (3, true, true),
            (4, false, true),
            (5, true, false),
            (6, false, false),
        ];
        assert_eq!(chat_groups(entries), vec![vec![3, 5]]);
    }

    #[test]
    fn a_gateway_rewind_with_nothing_sent_after_it_has_no_versions() {
        let entries = [(1, true, false), (2, false, false), (3, true, true), (4, false, true)];
        assert!(chat_groups(entries).is_empty());
    }

    #[test]
    fn a_gateway_run_with_two_questions_is_one_earlier_version() {
        // q3 was edited into q5, then q5 was edited into q7: the marks read as one run from q3, so q7 replaces q3.
        let entries = [
            (1, true, false),
            (2, false, false),
            (3, true, true),
            (4, false, true),
            (5, true, true),
            (6, false, true),
            (7, true, false),
        ];
        assert_eq!(chat_groups(entries), vec![vec![3, 7]]);
    }

    #[test]
    fn gateway_edits_of_two_messages_make_two_groups() {
        let entries = [
            (1, true, true),
            (2, false, true),
            (3, true, false),
            (4, false, false),
            (5, true, true),
            (6, false, true),
            (7, true, false),
        ];
        assert_eq!(chat_groups(entries), vec![vec![1, 3], vec![5, 7]]);
    }

    #[test]
    fn only_rows_whose_look_changed_are_measured_again() {
        let blocks = edited();
        let keys = [1, 2, 3, 4, 5, 7, 8, 9];
        let latest = layout(&blocks, &[vec![3, 7]], &HashMap::new());
        let earlier = layout(&blocks, &[vec![3, 7]], &HashMap::from([(3, 3)]));
        assert_eq!(changed(&keys, &latest, &keys, &earlier), vec![2..8]);
        assert!(changed(&keys, &latest, &keys, &latest).is_empty());
        // A block that came in above moves every row down one, which by itself changes nothing.
        let mut moved_keys = vec![0];
        moved_keys.extend(keys);
        let mut moved = vec![Row::default()];
        moved.extend(latest.iter().copied());
        assert!(changed(&keys, &latest, &moved_keys, &moved).is_empty());
    }
}
