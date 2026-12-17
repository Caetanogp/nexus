//! The top bar's pull request chip in few words, and the list its hover shows, as T3 Code's thread badge has them
//! (`ThreadPullRequestBadgeControl`, `ThreadPullRequestsMiniList`).
//!
//! The chip says the pull request that most needs the person and a count of the others ("#1504 +3"). When all of the
//! session's pull requests form one stack, it says "Stack of 3" beside a stack icon instead. Resting the pointer on the
//! chip lists them all with their states, each stack grouped and indented (`pull_stack::pull_list`). A row opens its
//! pull request. A click on the chip opens the card with the details, as before.
//!
//! The list opens after the sidebar card's delay and stays while the pointer moves from the chip onto it
//! (`session_peek::DELAY`, `CLOSE_DELAY`). The rules here are plain; `pull_chip.rs` draws and times them.

use gpui_kit::Task;
use nexus_pull_requests::pull_request::PullRequestStatus;
use nexus_pull_requests::stack;

/// What the chip says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::workspace) enum ChipText {
    /// One pull request, by its reference ("#1504"), and how many others the session has.
    Lead { reference: String, others: usize },
    /// All of them sit in one stack of `count`.
    Stack { count: usize },
}

impl ChipText {
    /// The chip's words: "#1504", "#1504 +3", or "Stack of 3".
    pub(in crate::workspace) fn label(&self) -> String {
        match self {
            ChipText::Lead { reference, others: 0 } => reference.clone(),
            ChipText::Lead { reference, others } => format!("{reference} +{others}"),
            ChipText::Stack { count } => format!("Stack of {count}"),
        }
    }

    /// Whether the chip draws the stack icon in place of the lead's state icon.
    pub(in crate::workspace) fn stacked(&self) -> bool {
        matches!(self, ChipText::Stack { .. })
    }
}

/// What the chip says for the session's pull requests `pulls`, `shown` being the one that most needs the person.
pub(in crate::workspace) fn chip_text(pulls: &[PullRequestStatus], shown: &PullRequestStatus) -> ChipText {
    let groups = stack::groups(pulls);
    if let [group] = groups.as_slice()
        && group.stacked()
    {
        return ChipText::Stack {
            count: group.rows.len(),
        };
    }
    ChipText::Lead {
        reference: shown.host.reference(shown.number),
        others: pulls.iter().filter(|pull| pull.url != shown.url).count(),
    }
}

/// Whether the chip has a list to show on hover: more than one pull request.
pub(in crate::workspace) fn lists(pulls: &[PullRequestStatus]) -> bool {
    pulls.len() > 1
}

/// Where the pointer is for the chip's hover list, and whether the list shows. One chip shows at a time: the open
/// session's.
#[derive(Default)]
pub(in crate::workspace) struct PullHover {
    /// The session whose chip the pointer came onto last.
    id: Option<String>,
    over_chip: bool,
    over_list: bool,
    shown: bool,
    /// The delay before it opens, or before it closes.
    pub(in crate::workspace) wait: Option<Task<()>>,
}

impl PullHover {
    /// The list of session `id`'s chip shows.
    pub(in crate::workspace) fn shows(&self, id: &str) -> bool {
        self.shown && self.id.as_deref() == Some(id)
    }

    /// The pointer came onto session `id`'s chip, or left it.
    pub(in crate::workspace) fn chip(&mut self, id: &str, over: bool) {
        if over && self.id.as_deref() != Some(id) {
            *self = PullHover {
                id: Some(id.to_string()),
                ..PullHover::default()
            };
        }
        self.over_chip = over;
    }

    /// The pointer came onto the list, or left it.
    pub(in crate::workspace) fn list(&mut self, over: bool) {
        self.over_list = over;
    }

    /// The open delay ran out. True when the list opens now: the pointer still rests on session `id`'s chip.
    pub(in crate::workspace) fn ripen(&mut self, id: &str) -> bool {
        let opens = !self.shown && self.over_chip && self.id.as_deref() == Some(id);
        self.shown |= opens;
        opens
    }

    /// The close delay ran out. True when the list closes now: the pointer is on neither the chip nor the list.
    pub(in crate::workspace) fn settle(&mut self) -> bool {
        let closes = self.shown && !self.over_chip && !self.over_list;
        if closes {
            self.shown = false;
        }
        closes
    }

    /// A press on the chip, or a row: the list goes at once, and waits again before it opens.
    pub(in crate::workspace) fn dismiss(&mut self) {
        self.shown = false;
        self.wait = None;
    }
}

#[cfg(test)]
#[path = "pull_hover_tests.rs"]
mod tests;
