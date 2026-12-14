//! The tool windows on their way back into this window: one ticket per tool (browser, files, commands) for the
//! detached window that asked to return here. `Workspace` holds one in `returns`. A ticket waits until its source
//! window and store are ready (`sync_*_return` in each `*_detach/returning.rs`).
use super::{browser_detach, commands_detach, files_detach};

#[derive(Default)]
pub(in crate::workspace) struct Returns {
    pub(in crate::workspace) browser: Option<browser_detach::Ticket>,
    pub(in crate::workspace) files: Option<files_detach::Ticket>,
    pub(in crate::workspace) commands: Option<commands_detach::Ticket>,
    /// Tests hand the browser tool its runs here instead of the window's.
    #[cfg(test)]
    pub(in crate::workspace) browser_runs: Option<super::runs::Runs>,
    /// Tests hand the files tool its runs here instead of the window's.
    #[cfg(test)]
    pub(in crate::workspace) files_runs: Option<super::runs::Runs>,
}

impl Returns {
    /// Whether any tool waits to come back. Without one, the window has nothing to settle.
    pub(in crate::workspace) fn pending(&self) -> bool {
        self.browser.is_some() || self.files.is_some() || self.commands.is_some()
    }

    /// Drops every ticket: the person went somewhere else, so no tool comes back on its own.
    pub(in crate::workspace) fn clear(&mut self) {
        self.browser = None;
        self.files = None;
        self.commands = None;
    }
}

#[cfg(test)]
mod tests {
    use super::Returns;

    #[test]
    fn a_new_window_waits_for_no_return() {
        let mut returns = Returns::default();
        assert!(!returns.pending());
        returns.clear();
        assert!(!returns.pending());
    }
}
