//! The Code session list as the window last read it: the read in flight, whether another one is owed, the error the
//! store gave, whether the first read landed, and the archived sessions and projects. `Workspace` holds one in
//! `code_list` and starts and ends a read only through these methods (`refresh_code_overview` in `code_recovery.rs`).
use crate::code::{ArchivedProject, CodeSession};
use gpui_kit::{SharedString, Task};

#[derive(Default)]
pub(in crate::workspace) struct CodeList {
    /// The running read. Project metadata reads repository files, so it never runs on the UI thread.
    refresh: Option<Task<()>>,
    /// Something changed while a read ran: read once more when it lands.
    refresh_again: bool,
    /// What the store said when it could not be opened or read.
    pub(in crate::workspace) error: Option<SharedString>,
    /// The first read for this scope landed.
    pub(in crate::workspace) loaded: bool,
    pub(in crate::workspace) custom_epoch: Option<uuid::Uuid>,
    /// This computer's and the servers' archived sessions, newest first.
    pub(in crate::workspace) archived: Vec<CodeSession>,
    /// This computer's archived projects, each with Unarchive in the "Archived" group.
    pub(in crate::workspace) archived_projects: Vec<ArchivedProject>,
}

impl CodeList {
    /// Asks for a read. Returns false when one is running: that read is then followed by one more.
    pub(in crate::workspace) fn begin(&mut self) -> bool {
        if self.refresh.is_some() {
            self.refresh_again = true;
            return false;
        }
        true
    }

    /// Holds the read that `begin` allowed, until it lands or is cancelled.
    pub(in crate::workspace) fn started(&mut self, read: Task<()>) {
        self.refresh = Some(read);
    }

    /// Drops the running read and any read owed after it.
    pub(in crate::workspace) fn cancel(&mut self) {
        self.refresh = None;
        self.refresh_again = false;
    }

    /// A read landed: the list is loaded. Returns whether another read is owed, and clears that ask.
    pub(in crate::workspace) fn landed(&mut self) -> bool {
        self.refresh = None;
        self.loaded = true;
        std::mem::take(&mut self.refresh_again)
    }
}

#[cfg(test)]
mod tests {
    use super::CodeList;

    #[gpui_kit::test]
    fn a_read_asked_while_one_runs_follows_it_once(cx: &mut gpui_kit::TestAppContext) {
        let mut list = CodeList::default();
        assert!(list.begin());
        list.started(cx.background_executor.spawn(async {}));
        assert!(!list.begin());
        assert!(!list.begin());
        assert!(list.landed());
        assert!(list.loaded);
        assert!(list.refresh.is_none());
        assert!(!list.landed());
    }

    #[gpui_kit::test]
    fn cancel_drops_the_read_and_the_one_owed(cx: &mut gpui_kit::TestAppContext) {
        let mut list = CodeList::default();
        list.started(cx.background_executor.spawn(async {}));
        assert!(!list.begin());
        list.cancel();
        assert!(list.refresh.is_none());
        assert!(!list.refresh_again);
        assert!(list.begin());
    }
}
