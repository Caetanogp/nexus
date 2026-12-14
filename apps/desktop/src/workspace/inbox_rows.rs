//! The rules behind other sessions' messages in a Code session's transcript (`Block::Inbox`), with no drawing: which
//! messages group, what a group's head says, which state wins, what a row keeps at a narrow width, the words for each
//! state and the keys their folds keep. `session_message/agent_messages.rs` draws them.

use std::collections::HashSet;
use std::ops::Range;

use nexus_workbench::event::{InboxRelation, InboxStatus};

use crate::code::Block;
use crate::models::inbox_message::InboxMessage;

/// The fold key of the pinned group: one per transcript, so it stays open while messages come and go. Event seqs
/// never reach it.
pub(super) const PINNED: i64 = i64::MAX - 1;

/// The message a block holds, when it is one.
pub(super) fn message(block: &Block) -> Option<&InboxMessage> {
    match block {
        Block::Inbox(message) => Some(message),
        _ => None,
    }
}

/// Whether any message waits, pinned at the end. The pinned ones come last, so it looks from the end.
pub(super) fn has_pinned(blocks: &[Block]) -> bool {
    blocks
        .iter()
        .rev()
        .take_while(|block| matches!(block, Block::Inbox(_) | Block::Queued { .. } | Block::Plan(_)))
        .any(|block| message(block).is_some_and(InboxMessage::pinned))
}

/// A run of consecutive inbox blocks that draws as one: a row when it holds one message, a group otherwise. The
/// pinned messages never join a delivered run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Group {
    pub start: usize,
    pub len: usize,
    pub pinned: bool,
}

impl Group {
    pub(super) fn range(&self) -> Range<usize> {
        self.start..self.start + self.len
    }

    /// Its messages, in order.
    pub(super) fn messages<'a>(&self, blocks: &'a [Block]) -> Vec<&'a InboxMessage> {
        blocks[self.range()].iter().filter_map(message).collect()
    }

    /// The key its fold keeps: [`PINNED`] while it waits, else its first message's place (the carrying row's seq, or
    /// a cancelled or expired message's state event).
    pub(super) fn key(&self, blocks: &[Block]) -> i64 {
        blocks
            .get(self.start)
            .and_then(message)
            .and_then(|message| message.anchor)
            .unwrap_or(PINNED)
    }
}

/// Every group in `blocks`, in order. Rows draw with `group_at`; tests check the whole split.
#[cfg(test)]
pub(super) fn groups(blocks: &[Block]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (ix, block) in blocks.iter().enumerate() {
        let Some(message) = message(block) else { continue };
        match groups.last_mut() {
            Some(group) if group.start + group.len == ix && group.pinned == message.pinned() => group.len += 1,
            _ => groups.push(Group {
                start: ix,
                len: 1,
                pinned: message.pinned(),
            }),
        }
    }
    groups
}

/// The group block `ix` is in: it looks only at its neighbours, so a row may ask it as it draws.
pub(super) fn group_at(blocks: &[Block], ix: usize) -> Option<Group> {
    let pinned = message(blocks.get(ix)?)?.pinned();
    let joins = |block: &Block| message(block).is_some_and(|message| message.pinned() == pinned);
    let start = blocks[..ix]
        .iter()
        .rposition(|block| !joins(block))
        .map_or(0, |at| at + 1);
    let end = blocks[ix..]
        .iter()
        .position(|block| !joins(block))
        .map_or(blocks.len(), |at| ix + at);
    Some(Group {
        start,
        len: end - start,
        pinned,
    })
}

/// How much a state asks for the person's eye, least first: a group's head shows the most urgent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Urgency {
    Read,
    Delivered,
    TakenBack,
    Expired,
    Waiting,
}

pub(super) fn urgency(state: InboxStatus) -> Urgency {
    match state {
        InboxStatus::Pending => Urgency::Waiting,
        InboxStatus::Expired => Urgency::Expired,
        InboxStatus::Cancelled => Urgency::TakenBack,
        InboxStatus::Delivered => Urgency::Delivered,
        InboxStatus::Read => Urgency::Read,
    }
}

/// What a group's head says after its count: the most urgent state, and how many are in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Summary {
    pub urgency: Urgency,
    pub count: usize,
    /// "2 waiting", "1 expired", "1 taken back", "delivered", "read".
    pub words: String,
}

/// The summary of a group's `states`; None for no states.
pub(super) fn group_summary(states: &[InboxStatus]) -> Option<Summary> {
    let urgency = states.iter().map(|state| urgency(*state)).max()?;
    let count = states.iter().filter(|state| self::urgency(**state) == urgency).count();
    let words = match urgency {
        Urgency::Waiting => format!("{count} waiting"),
        Urgency::Expired => format!("{count} expired"),
        Urgency::TakenBack => format!("{count} taken back"),
        Urgency::Delivered => "delivered".to_string(),
        Urgency::Read => "read".to_string(),
    };
    Some(Summary { urgency, count, words })
}

/// What a group's head says before its summary: "3 messages from sessions", or "3 messages" when narrow.
pub(super) fn group_label(count: usize, narrow: bool) -> String {
    if narrow {
        format!("{count} messages")
    } else {
        format!("{count} messages from sessions")
    }
}

/// The pinned group's summary, counting the person's queued rows that go first: "3 waiting, after your 2", or
/// "3 waiting, after this turn" while a turn runs with nothing queued. Any other summary stays as it is.
pub(super) fn pinned_summary(summary: &Summary, queued: usize, running: bool) -> String {
    match (summary.urgency, queued, running) {
        (Urgency::Waiting, 0, true) => format!("{}, after this turn", summary.words),
        (Urgency::Waiting, 0, false) => summary.words.clone(),
        (Urgency::Waiting, queued, _) => format!("{}, after your {queued}", summary.words),
        _ => summary.words.clone(),
    }
}

/// What a row keeps at the composer's width: the state's mark always, then more as there is room. The steps are the
/// composer strip's (`composer_strip::strip_tier`, `ComposerLayout::control_icons`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RowParts {
    /// The relation tag shows; else it moves to the logo's tooltip.
    pub relation: bool,
    /// The state's words show; else they move to the tooltip.
    pub state_words: bool,
    pub first_line: bool,
    /// The group's head says "{n} messages".
    pub short_head: bool,
    /// How many logos a group's stack shows before "+N".
    pub stack: usize,
}

impl RowParts {
    /// The parts at the strip's steps: `where_icons` (under 600 px), `control_icons` (520 px and under) and
    /// `two_rows` (under 360 px).
    pub(super) fn at_steps(where_icons: bool, control_icons: bool, two_rows: bool) -> RowParts {
        RowParts {
            relation: !where_icons,
            state_words: !control_icons,
            first_line: !control_icons,
            short_head: control_icons,
            stack: if two_rows { 2 } else { STACK_SHOWN },
        }
    }
}

/// How many senders a group's stack shows before "+N" with room (`presence::STACK_SHOWN`).
pub(super) const STACK_SHOWN: usize = 4;

/// The parts at a composer box `width`, by the strip's own steps. The view reads the steps from `ComposerLayout`.
#[cfg(test)]
pub(super) fn row_parts(width: f32) -> RowParts {
    RowParts::at_steps(width < 600., width <= 520., width < 360.)
}

/// A group's logo stack: one disc per distinct agent among its senders (`None`, an unknown agent, counts as one), in
/// first-seen order. Returns the `shown` first, and how many more distinct agents the "+N" counts.
pub(super) fn stack_agents<T: PartialEq + Copy>(
    agents: impl IntoIterator<Item = Option<T>>,
    shown: usize,
) -> (Vec<Option<T>>, usize) {
    let mut distinct: Vec<Option<T>> = Vec::new();
    for agent in agents {
        if !distinct.contains(&agent) {
            distinct.push(agent);
        }
    }
    let more = distinct.len().saturating_sub(shown);
    distinct.truncate(shown);
    (distinct, more)
}

/// The word a relation shows as its tag, and in the row's label.
pub(super) fn relation_word(relation: InboxRelation) -> &'static str {
    match relation {
        InboxRelation::Peer => "peer",
        InboxRelation::Parent => "parent",
        InboxRelation::Child => "subsession",
        InboxRelation::Notice => "notice",
    }
}

/// What a waiting message waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wait {
    /// The turn that runs: it goes when it ends, or sooner if the agent reads its inbox.
    Turn,
    /// The person's own queued messages go first.
    YourMessage,
    /// The session is stopped: it goes when the person resumes it. `CodeSession` has no halt state yet, so the view
    /// never picks it.
    #[cfg_attr(not(test), allow(dead_code))]
    Resume,
}

/// The mark beside a state's words: a 12 px icon in `faint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Clock,
    Check,
    DoubleCheck,
    Ban,
    TimerOff,
    Archive,
}

pub(super) fn state_mark(message: &InboxMessage) -> Mark {
    match message.state {
        InboxStatus::Pending => Mark::Clock,
        InboxStatus::Delivered => Mark::Check,
        InboxStatus::Read => Mark::DoubleCheck,
        InboxStatus::Cancelled => Mark::Ban,
        InboxStatus::Expired if message.reason.as_deref() == Some("target_archived") => Mark::Archive,
        InboxStatus::Expired => Mark::TimerOff,
    }
}

/// Whether the state's words show only under the pointer, as a message's receipt does.
pub(super) fn words_on_hover(state: InboxStatus) -> bool {
    matches!(state, InboxStatus::Delivered | InboxStatus::Read)
}

/// A state's words: "Waits for this turn", "Delivered", "Read 14:06", "Taken back by Fix CI", "Expired: …", with
/// " · Edited" once its sender rewrote it. `clock` gives the local time of a moment ("14:06").
pub(super) fn state_words(message: &InboxMessage, wait: Wait, clock: impl Fn(i64) -> String) -> String {
    let title = sender_title(message);
    let words = match message.state {
        InboxStatus::Pending => match wait {
            Wait::Turn => "Waits for this turn".to_string(),
            Wait::YourMessage => "Waits for your message".to_string(),
            Wait::Resume => "Waits until you resume".to_string(),
        },
        InboxStatus::Delivered if message.during_turn => "Delivered during the turn".to_string(),
        InboxStatus::Delivered => "Delivered".to_string(),
        InboxStatus::Read => format!("Read {}", clock(message.state_at)),
        InboxStatus::Cancelled => match message.reason.as_deref() {
            Some("refused") => "Not delivered: refused".to_string(),
            _ => format!("Taken back by {title}"),
        },
        InboxStatus::Expired => match message.reason.as_deref() {
            Some("ttl") => "Expired: not delivered in 24 h".to_string(),
            Some("target_archived") => "Expired: this session was archived".to_string(),
            _ => "Expired".to_string(),
        },
    };
    if message.edited {
        format!("{words} · Edited")
    } else {
        words
    }
}

/// The state's tooltip, which says it in full. `agent`: the agent this session runs.
pub(super) fn state_tip(message: &InboxMessage, wait: Wait, agent: &str, clock: impl Fn(i64) -> String) -> String {
    let title = sender_title(message);
    let tip = match message.state {
        InboxStatus::Pending => match wait {
            Wait::Turn => format!("Delivered to {agent} when this turn ends, or sooner if it reads its inbox"),
            Wait::YourMessage => "Your queued messages go first".to_string(),
            Wait::Resume => "Delivered when you resume this session".to_string(),
        },
        InboxStatus::Delivered => format!("Delivered to {agent} at {}", clock(message.state_at)),
        InboxStatus::Read => format!("Read by {agent} at {}", clock(message.state_at)),
        InboxStatus::Cancelled => match message.reason.as_deref() {
            Some("refused") => format!("{agent} refused this message"),
            _ => format!("{title} took this message back"),
        },
        InboxStatus::Expired => match message.reason.as_deref() {
            Some("target_archived") => "This session was archived before it arrived".to_string(),
            _ => "Nobody received it within 24 hours".to_string(),
        },
    };
    if message.edited {
        format!("{tip}. {title} rewrote it")
    } else {
        tip
    }
}

/// The sender's title, as the row shows it.
pub(super) fn sender_title(message: &InboxMessage) -> &str {
    let nexus_workbench::event::Sender::Session { title, .. } = &message.from;
    title
}

/// The text's first line, as a folded row shows it after the title.
pub(super) fn first_line(text: &str) -> &str {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("")
}

/// A group head's label for a screen reader.
pub(super) fn group_aria(count: usize, summary: &str, open: bool) -> String {
    let fold = if open { "expanded" } else { "collapsed" };
    format!("{count} messages from other sessions, {summary}, {fold}")
}

/// A row's label for a screen reader: who, which agent, how related, its state, and its fold.
pub(super) fn row_aria(title: &str, agent: Option<&str>, relation: InboxRelation, state: &str, open: bool) -> String {
    let agent = agent.map(|agent| format!(", {agent}")).unwrap_or_default();
    let fold = if open { "Expanded" } else { "Collapsed" };
    format!(
        "Message from {title}{agent}, {} session. {state}. {fold}",
        relation_word(relation)
    )
}

/// The fold slots, as `CodeView::messages_turned` keeps them: a group by `(key, None)`, a row by `(key, Some(id))`.
pub(super) type Turned = HashSet<(i64, Option<usize>)>;

/// Whether a group is open: every one starts folded.
pub(super) fn group_open(turned: &Turned, key: i64) -> bool {
    turned.contains(&(key, None))
}

/// Whether message `id` in the group keyed `key` is open. A row opened while it waited stays open where it was
/// delivered.
pub(super) fn row_open(turned: &Turned, key: i64, id: i64) -> bool {
    turned.contains(&(key, Some(id as usize))) || turned.contains(&(PINNED, Some(id as usize)))
}

/// Open or fold message `id` in the group keyed `key`.
pub(super) fn toggle_row(turned: &mut Turned, key: i64, id: i64) {
    let open = row_open(turned, key, id);
    turned.remove(&(PINNED, Some(id as usize)));
    turned.remove(&(key, Some(id as usize)));
    if !open {
        turned.insert((key, Some(id as usize)));
    }
}

/// Open or fold the group keyed `key`.
pub(super) fn toggle_group(turned: &mut Turned, key: i64) {
    if !turned.remove(&(key, None)) {
        turned.insert((key, None));
    }
}

#[cfg(test)]
#[path = "inbox_rows_tests.rs"]
mod tests;
