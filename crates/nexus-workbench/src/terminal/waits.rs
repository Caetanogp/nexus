//! Whether the agent waits on a running command ([`super::Info::waits`]): its exit wakes the agent, or a turn may
//! still be reading it. A command nobody waits on, such as a dev server, only runs in the background.
//!
//! The first of these that fits decides, and none reads the command's text:
//!
//! 1. the person moved it ([`Execution::move_to`]): their choice holds until it ends;
//! 2. `keep_running`: the agent said it outlives the turn, so no, also when it is watched to report a crash;
//! 3. `watch`: its exit sends the agent a notice, so yes;
//! 4. neither: yes while the turn runs, and no once the turn is over, for nothing wakes the agent then.
//!
//! The person's own command is never the agent's to wait on. An interactive shell is left out: it waits on the person.

use super::{Execution, Info, Terminals};
use crate::agents::TaskBook;
use crate::event::TaskStatus;

#[cfg(test)]
#[path = "waits_tests.rs"]
mod tests;

impl Terminals {
    /// Session `thread` runs no turn now: its agent no longer waits on the running commands that have no exit notice.
    /// They stay so in later turns. A sub-agent's command is skipped while the sub-agent runs: it may be reading it.
    pub(crate) fn turn_over(&self, scope: &str, thread: &str, book: &TaskBook) {
        let registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        for entry in &registry.entries {
            if entry.scope != scope || entry.thread != thread {
                continue;
            }
            let mut state = entry.state();
            if !state.info.runs() || state.moved || state.watch.requested {
                continue;
            }
            let read = state
                .info
                .parent_agent_id
                .as_deref()
                .and_then(|parent| book.subagent(parent))
                .is_some_and(|(status, _)| status == TaskStatus::Running);
            if !read {
                state.info.waits = false;
            }
        }
    }
}

impl Execution {
    /// The person says whether the agent waits on this running command. It changes no exit notice.
    pub(super) fn move_to(&self, waits: bool) -> Result<Info, String> {
        let info = {
            let mut state = self.state();
            if !state.info.runs() {
                return Err("terminal_not_running".into());
            }
            state.moved = true;
            state.info.waits = waits;
            self.persist(&state, "move")?;
            state.info.clone()
        };
        self.changed();
        Ok(info)
    }
}
