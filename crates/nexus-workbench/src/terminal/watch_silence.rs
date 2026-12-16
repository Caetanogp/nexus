//! Silent watched commands. A watched command that never exits, such as a deadlocked test, sends no exit notice, so
//! its session waits forever. Once it has printed nothing for [`WATCH_SILENCE`], the session gets one notice that the
//! command may be hung. The notice takes a wake-up slot only when the budget has room; without room it is not sent.

use std::time::Duration;

use super::{Terminals, notice_name};
use crate::steered_notices::NoticeKind;
use crate::{WatchNoticeLimit, Workbench};

/// How long a running watched command prints nothing before its session is told it may be hung.
pub const WATCH_SILENCE: Duration = Duration::from_secs(15 * 60);

/// A silent watched command whose session gets a notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Silent {
    pub(crate) thread: String,
    pub(crate) id: String,
    /// The name the agent saw, cleaned for a sentence; its id when it had none.
    pub(crate) name: String,
}

/// The notice for a silent watched command.
pub(crate) fn silence_notice(silent: &Silent, silent_for: Duration) -> String {
    let minutes = silent_for.as_secs() / 60;
    let name = if silent.name == silent.id {
        silent.id.clone()
    } else {
        format!("\"{}\" ({})", silent.name, silent.id)
    };
    format!(
        "The watched command {name} has printed nothing for {minutes} min; it may be hung. Check it with \
         terminal_read, or stop it with terminal_stop."
    )
}

impl Terminals {
    /// The running watched commands of `scope` silent for at least `silent_for` and not named yet. Each is named once:
    /// it is marked told, and a slot of its session's budget is taken for it. A command whose session has no room is
    /// marked told too, and left out.
    pub(crate) fn silent_watched(&self, scope: &str, silent_for: Duration, limit: WatchNoticeLimit) -> Vec<Silent> {
        let mut registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let mut found = Vec::new();
        for entry in &registry.entries {
            if entry.scope != scope {
                continue;
            }
            let mut state = entry.state();
            let watch = &state.watch;
            let silent = state
                .idle_ms()
                .is_some_and(|idle| idle >= silent_for.as_millis() as u64);
            if !watch.requested || watch.done || watch.quiet_told || state.keep_running || state.info.interactive {
                continue;
            }
            if !silent {
                continue;
            }
            state.watch.quiet_told = true;
            let name = match notice_name(&state.info.for_agent().name).as_str() {
                "" => state.info.id.clone(),
                name => name.to_string(),
            };
            found.push(Silent {
                thread: entry.thread.clone(),
                id: state.info.id.clone(),
                name,
            });
        }
        found.retain(|silent| {
            let room = registry.watch_budget.has_room(&silent.thread, limit);
            if room {
                registry.watch_budget.try_take(&silent.thread, limit);
            }
            room
        });
        found
    }
}

impl Workbench {
    /// Tells each session whose watched command has printed nothing for `silent_for` that it may be hung, once per
    /// command. Called at each sweep with [`WATCH_SILENCE`].
    pub fn sweep_hung_watches(&self, silent_for: Duration) {
        let scope = self.config().scope.clone();
        let limit = self.watch_notice_limit();
        for silent in self.inner.terminals.silent_watched(&scope, silent_for, limit) {
            if !self.has_thread(&silent.thread) {
                continue;
            }
            let text = silence_notice(&silent, silent_for);
            if let Err(error) = self.deliver_notice(&silent.thread, &text, NoticeKind::Watch) {
                eprintln!(
                    "nexus-workbench: {}: the silence notice of watched command {} was not sent: {error}",
                    silent.thread, silent.id
                );
                self.note_watch(&silent.thread, format!("{text} The agent was not told: {error}"));
            }
        }
    }
}
