//! The Commands pane's three tabs: which one holds a command, and what each says it is.
use super::{Entry, SharedTerminals};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// What the agent waits on, the shells, and the requests that need the person.
    #[default]
    Active,
    /// What only runs: the agent does not wait on it (`Entry::waits`).
    Background,
    /// What ended.
    History,
}

impl Tab {
    pub(super) const ALL: [Tab; 3] = [Tab::Active, Tab::Background, Tab::History];

    pub(super) fn id(self) -> &'static str {
        match self {
            Tab::Active => "commands-active",
            Tab::Background => "commands-background",
            Tab::History => "commands-history",
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Tab::Active => "Active",
            Tab::Background => "Background",
            Tab::History => "History",
        }
    }

    /// What the tab holds, for its tooltip.
    pub(crate) fn tip(self) -> &'static str {
        match self {
            Tab::Active => "Commands the agent waits on, your shells,\nand requests that need you",
            Tab::Background => "Commands that keep running, such as a dev server.\nThe agent does not wait on them",
            Tab::History => "Commands that finished, failed, stopped or were declined",
        }
    }
}

/// A running command's Move: the `waits` it asks for and its tooltip. A command the agent waits on goes to
/// Background, and the agent stops waiting; one in Background comes back to Active, and the agent waits again.
pub(super) fn move_action(waits: bool) -> (bool, &'static str) {
    if waits {
        (
            false,
            "Move to Background\nThe agent stops waiting. The command keeps running",
        )
    } else {
        (true, "Move to Active\nThe agent waits for it again")
    }
}

impl SharedTerminals {
    /// The tab the pane shows. With no History the pane has one list: Active.
    pub(super) fn tab(&self) -> Tab {
        if self.history_allowed { self.tab } else { Tab::Active }
    }

    /// The tab that holds `entry`. A command that just ended stays in the tab it ran in for its 5 seconds
    /// (`finished.rs`), then goes to History.
    pub(super) fn tab_of(&self, entry: &Entry) -> Tab {
        if !entry.active() && !self.lingering(&entry.id) {
            return Tab::History;
        }
        // A request needs the person, whatever the command does once it runs.
        if entry.waits || entry.status == "awaitingUser" || !self.history_allowed {
            Tab::Active
        } else {
            Tab::Background
        }
    }

    pub(super) fn in_tab(&self, entry: &Entry, tab: Tab) -> bool {
        self.read_only || self.tab_of(entry) == tab
    }

    /// The tab that holds the command `id`; None when the pane does not know it.
    pub(super) fn tab_with(&self, id: &str) -> Option<Tab> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| self.tab_of(entry))
    }
}
