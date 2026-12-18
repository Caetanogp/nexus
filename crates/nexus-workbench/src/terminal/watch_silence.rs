//! Silent watched commands. A watched command that never exits, such as a deadlocked test, sends no exit notice, so
//! its session waits forever. Once it has printed nothing for [`WATCH_SILENCE`], the session gets one notice that the
//! command may be hung. The notice takes a wake-up slot only when the budget has room; without room it is not sent.

use std::time::Duration;

use super::{Terminals, notice_name};
use crate::event::{NoticeKind as RowKind, SilentNotice};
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

/// What the notice says between the command and its minutes.
const SILENT_FOR: &str = " has printed nothing for ";
/// What ends the notice, after its minutes.
const MAY_BE_HUNG: &str = " min; it may be hung. Check it with terminal_read, or stop it with terminal_stop.";

/// The notice for a silent watched command. Its row carries [`silence_kind`].
pub(crate) fn silence_notice(silent: &Silent, silent_for: Duration) -> String {
    let minutes = silent_for.as_secs() / 60;
    let name = if silent.name == silent.id {
        silent.id.clone()
    } else {
        format!("\"{}\" ({})", silent.name, silent.id)
    };
    format!("The watched command {name}{SILENT_FOR}{minutes}{MAY_BE_HUNG}")
}

/// What [`silence_notice`]'s row says, for the app to draw as the command's step. `delivered`: the agent was told.
pub(crate) fn silence_kind(silent: &Silent, silent_for: Duration, delivered: bool) -> RowKind {
    RowKind::Silent(SilentNotice {
        id: silent.id.clone(),
        name: if silent.name == silent.id {
            String::new()
        } else {
            silent.name.clone()
        },
        minutes: silent_for.as_secs() / 60,
        delivered,
    })
}

/// What follows the notice in the row for one the agent could not take.
const NOT_TOLD: &str = " The agent was not told: ";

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
            let row = silence_kind(&silent, silent_for, true);
            if let Err(error) = self.deliver_notice(&silent.thread, &text, NoticeKind::Watch, Some(row)) {
                eprintln!(
                    "nexus-workbench: {}: the silence notice of watched command {} was not sent: {error}",
                    silent.thread, silent.id
                );
                let untold = silence_kind(&silent, silent_for, false);
                self.note_watch(&silent.thread, untold.notice(format!("{text}{NOT_TOLD}{error}")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::notice::legacy;

    #[test]
    fn the_row_says_what_its_words_say_to_an_old_reader() {
        let silent = |name: &str| Silent {
            thread: "t".into(),
            id: "cmd-1".into(),
            name: name.into(),
        };
        let read = |name: &str, delivered| {
            Some(RowKind::Silent(SilentNotice {
                id: "cmd-1".into(),
                name: name.into(),
                minutes: 15,
                delivered,
            }))
        };
        let named = silent("cargo test");
        let text = silence_notice(&named, WATCH_SILENCE);
        assert_eq!(
            text,
            "The watched command \"cargo test\" (cmd-1) has printed nothing for 15 min; it may be hung. Check it with \
             terminal_read, or stop it with terminal_stop."
        );
        assert_eq!(Some(silence_kind(&named, WATCH_SILENCE, true)), read("cargo test", true));
        assert_eq!(legacy::kind(&text), read("cargo test", true));
        // A command with no name goes by its id, and its row names none.
        let bare = silent("cmd-1");
        assert_eq!(Some(silence_kind(&bare, WATCH_SILENCE, true)), read("", true));
        assert_eq!(legacy::kind(&silence_notice(&bare, WATCH_SILENCE)), read("", true));
        let untold = format!("{text}{NOT_TOLD}the session is halted");
        assert_eq!(Some(silence_kind(&named, WATCH_SILENCE, false)), read("cargo test", false));
        assert_eq!(legacy::kind(&untold), read("cargo test", false));
    }
}
