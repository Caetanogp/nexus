//! A transcript drawn outside the session page, with the session's rows: fold heads and rails, thoughts, tool rows,
//! answers, messages and turn footers (`code_view.rs`, `code_folds.rs`). A view that owns a conversation is a
//! [`TranscriptHost`]: it keeps the blocks, the rows' open states ([`RowState`]) and the list ([`TranscriptList`]),
//! and draws each item with [`item`]. The side chat is one. What only one host has, such as Rewind and Edit on a
//! message, it adds through the trait's slots.

mod list;
mod message;
mod rows;
mod tools;
mod turn;

pub use list::{TranscriptList, sync};
pub use rows::item;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use gpui_kit::component::text::{MarkdownPlugin, TextViewState};
use gpui_kit::*;
use nexus_desktop_models::code_blocks::Block;
use nexus_desktop_sessions::code_folds::Key;
use nexus_desktop_ui::palette::Palette;
use nexus_workbench::event::SessionAgent;

use crate::{message_actions, message_versions};

/// The element ids of one host's rows, so two transcripts in a window never share a state. Make it with
/// [`row_ids!`](crate::row_ids).
pub struct RowIds {
    pub row: &'static str,
    pub work: &'static str,
    pub earlier: &'static str,
    pub fold: &'static str,
    pub fold_row: &'static str,
    pub thought: &'static str,
    pub thought_body: &'static str,
    pub tool: &'static str,
    pub output_all: &'static str,
    pub turn: &'static str,
    pub turn_row: &'static str,
    pub turn_copy: &'static str,
    pub turn_fade: &'static str,
    pub message: &'static str,
    pub message_copy: &'static str,
    pub message_time: &'static str,
    pub message_time_fade: &'static str,
    pub version: &'static str,
    pub version_back: &'static str,
}

/// The [`RowIds`](crate::transcript::RowIds) that start with a prefix: `row_ids!("side")` makes `side-row`,
/// `side-tool` and so on.
#[macro_export]
macro_rules! row_ids {
    ($prefix:literal) => {
        $crate::transcript::RowIds {
            row: concat!($prefix, "-row"),
            work: concat!($prefix, "-work"),
            earlier: concat!($prefix, "-earlier"),
            fold: concat!($prefix, "-fold"),
            fold_row: concat!($prefix, "-fold-row"),
            thought: concat!($prefix, "-thought"),
            thought_body: concat!($prefix, "-thought-body"),
            tool: concat!($prefix, "-tool"),
            output_all: concat!($prefix, "-output-all"),
            turn: concat!($prefix, "-turn"),
            turn_row: concat!($prefix, "-turn-row"),
            turn_copy: concat!($prefix, "-turn-copy"),
            turn_fade: concat!($prefix, "-turn-actions-fade"),
            message: concat!($prefix, "-user-message"),
            message_copy: concat!($prefix, "-user-copy"),
            message_time: concat!($prefix, "-user-time"),
            message_time_fade: concat!($prefix, "-user-time-fade"),
            version: $prefix,
            version_back: concat!($prefix, "-version-back"),
        }
    };
}

/// What the person opened, hovers and copied in a transcript. It outlives a read: rows keep their state as blocks
/// arrive.
#[derive(Default)]
pub struct RowState {
    pub folds: HashMap<Key, bool>,
    pub all_folds: HashSet<i64>,
    /// The thoughts (`thought-<row>`) and tool calls (by call id) that are open.
    pub open: HashSet<String>,
    /// The tool calls whose whole output shows.
    pub all_output: HashSet<String>,
    /// The turn under the pointer (the row it is over, and its end's seq) and the message: their actions show. The
    /// row tells a row's leave apart from the next row's enter in the same turn.
    hovered_turn: Option<(usize, i64)>,
    hovered_message: Option<i64>,
    /// What Copy last copied: a message's seq, or a turn's as `-seq - 1`.
    copied: Option<i64>,
    /// Each hover footer's fade, keyed as `copied` is: the session's footer motion (`message_actions.rs`).
    footers: RefCell<HashMap<i64, message_actions::Motion>>,
    /// The edited messages' versions and which one shows (`message_versions.rs`): ‹ 2 / 2 › on the message.
    pub versions: message_versions::Versions,
}

impl RowState {
    /// The fade of the hover footer `key` names (a message's seq, a turn's `-seq - 1`): the session's footer motion.
    fn footer_frame(&self, key: i64, shown: bool, cx: &App) -> Option<message_actions::Frame> {
        self.footers
            .borrow_mut()
            .entry(key)
            .or_default()
            .update(shown, std::time::Instant::now(), cx.reduce_motion())
    }
}

/// The person's message a host adds its own parts to.
#[derive(Clone, Copy)]
pub struct Message {
    pub seq: i64,
    /// A linked session wrote it.
    pub linked: bool,
    /// A later rewind took it back.
    pub rewound: bool,
}

/// A message's receipt, drawn with its footer's fade.
pub type ReceiptSlot = Box<dyn FnOnce(Option<message_actions::Frame>) -> AnyElement>;

/// What a host adds to a message.
#[derive(Default)]
pub struct MessageSlots {
    /// Actions before Copy, each 24px wide.
    pub actions: Vec<AnyElement>,
    /// The editor in the message's place.
    pub editor: Option<AnyElement>,
    /// A question under the message, such as Rewind's. The message's footer stays while it shows.
    pub under: Option<AnyElement>,
    /// Its checks, at the footer's right end: they show without the pointer.
    pub receipt: Option<ReceiptSlot>,
}

/// A view that shows a conversation with the session's rows.
pub trait TranscriptHost: Sized + 'static {
    /// The chips that open a file an answer names.
    type Files: MarkdownPlugin;
    const IDS: RowIds;

    fn blocks(&self) -> &[Block];
    fn state(&self) -> &RowState;
    /// The blocks with the state and the list to change by them.
    fn parts_mut(&mut self) -> (&[Block], &mut RowState, &mut TranscriptList);
    fn list(&self) -> &TranscriptList;
    /// The text view of the answer at `ix`, once it is made.
    fn text(&self, ix: usize) -> Option<Entity<TextViewState>>;
    fn files(&self, palette: Palette) -> Option<Self::Files>;
    /// The agent of the turn at `ix`, when its events do not name one.
    fn agent(&self, ix: usize) -> SessionAgent;
    /// Whether the turn the call at `ix` belongs to still runs: a call with no result then shows as at work.
    fn running(&self, ix: usize) -> bool;

    fn state_mut(&mut self) -> &mut RowState {
        self.parts_mut().1
    }
    /// What the host draws in row `ix` beyond its block, as a number that changes when that changes the row's height.
    fn extra(&self, _ix: usize, _cx: &App) -> u64 {
        0
    }
    fn message_slots(&self, _message: Message, _palette: Palette, _cx: &mut Context<Self>) -> MessageSlots {
        MessageSlots::default()
    }
    /// An action after Copy on the turn that ends at `ix`. The turn's footer stays while it has one.
    fn turn_action(&self, _ix: usize, _palette: Palette, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
}

/// Copy `text`, and show a check on `key`'s Copy for a moment.
fn copy<H: TranscriptHost>(host: &mut H, key: i64, text: String, cx: &mut Context<H>) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    host.state_mut().copied = Some(key);
    cx.notify();
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1500))
            .await;
        // The view may be gone by now: then there is no check to take back.
        this.update(cx, |this, cx| {
            if this.state().copied == Some(key) {
                this.state_mut().copied = None;
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}
