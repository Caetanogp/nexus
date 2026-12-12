//! When a session that has not started reads again the commands it borrows (`slash.rs`, `recent_sources`). The list
//! is read each time a "/" appears in the composer, not once per app run: a skill added while the app runs shows at
//! the next "/", once a session has reported it.

use nexus_workbench::event::SessionAgent;

/// The project and agent a borrowed list is for.
pub type RecentKey = (Option<String>, SessionAgent);

/// What an edit of a new session's composer does with the borrowed list.
#[derive(Debug, PartialEq)]
pub enum Refresh {
    /// Nothing: no "/" in the text, or the "/" was already there at the last edit.
    Keep,
    /// Read the list again. `clear`: the list on hand is another project's or agent's, so the menu drops it; else it
    /// stays on screen until the new read lands.
    Read { clear: bool },
}

/// `held`: the key of the list on hand. `was_typed`: the text had a "/" at the last edit. `typed`: it has one now.
pub fn refresh(held: Option<&RecentKey>, key: &RecentKey, was_typed: bool, typed: bool) -> Refresh {
    let same = held == Some(key);
    match (typed, same) {
        (false, _) => Refresh::Keep,
        (true, false) => Refresh::Read { clear: true },
        (true, true) if was_typed => Refresh::Keep,
        (true, true) => Refresh::Read { clear: false },
    }
}

#[cfg(test)]
mod tests {
    use super::{Refresh, refresh};
    use nexus_workbench::event::SessionAgent;

    #[test]
    fn each_new_slash_reads_the_list_again_and_more_keys_do_not() {
        let a = (Some("a".to_string()), SessionAgent::Claude);
        let b = (Some("b".to_string()), SessionAgent::Claude);
        let codex = (Some("a".to_string()), SessionAgent::Codex);
        // No "/": nothing to read.
        assert_eq!(refresh(None, &a, false, false), Refresh::Keep);
        // The first "/" reads.
        assert_eq!(refresh(None, &a, false, true), Refresh::Read { clear: true });
        // More keys after it: the read stands.
        assert_eq!(refresh(Some(&a), &a, true, true), Refresh::Keep);
        // A new "/" after the text lost its "/" (sent, erased): read again, keeping the old list meanwhile.
        assert_eq!(refresh(Some(&a), &a, false, true), Refresh::Read { clear: false });
        // Another project or agent: read, and drop the list that is not its own.
        assert_eq!(refresh(Some(&a), &b, true, true), Refresh::Read { clear: true });
        assert_eq!(refresh(Some(&a), &codex, true, true), Refresh::Read { clear: true });
    }
}
