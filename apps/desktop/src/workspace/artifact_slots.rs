//! Which artifact the Workbench's Artifacts tab holds for each scope (a session, a saved chat, a draft's project, or
//! anywhere else), as a state machine. The tab used to hold one artifact for the whole window, so switching sessions
//! showed the last session's page in every other one. Commands and the Browser already keep one per scope
//! (`side_pane.rs`); the Artifacts tab now does too.
//!
//! The Workspace keeps the shown scope's artifact where it always did (`Workspace::page`). This machine holds the
//! others, and decides where each change goes:
//!
//! ```text
//!   switch(to)            the shown artifact parks under the scope it was for; `to`'s own comes back
//!   switch(to), carrying  the shown artifact moves to `to`, replacing what `to` held (Library's Open in session)
//!   request()             an artifact asked of Gateway belongs to the scope on screen when it was asked
//!   land()                its answer shows when that scope still shows, else parks for it
//! ```
//!
//! What a parked slot holds is the Workspace's business (`T`): a live panel, or how to open it again.

use std::collections::{HashMap, VecDeque};

/// The card a request opens a page for (a page id and a version), which reads "Opened" once it shows.
pub(super) type Block = Option<(String, u32)>;

/// An artifact asked of Gateway, until its answer arrives.
#[derive(Debug, Clone, PartialEq)]
struct Request {
    /// Nexus UI's path the request names, which Gateway's answer carries back (`PageFrame::path`, `ChatText::path`).
    path: String,
    /// The scope that asked: the answer belongs to it, wherever the person is when it arrives.
    scope: String,
    /// It reopens what the scope showed before, as the person comes back: it does not pull the Workbench open.
    restore: bool,
    block: Block,
}

/// What a switch of scope does to the Artifacts tab.
#[derive(Debug, PartialEq)]
pub(super) enum Switch<T> {
    /// The same scope: nothing moves.
    Same,
    /// The first scope the window shows, or a carried artifact: the shown one stays on screen, for the new scope.
    Keep,
    /// Another scope: the shown artifact parks under `from` (when there was one), and the new scope's comes back, if
    /// it had one.
    Swap { from: Option<String>, back: Option<T> },
}

/// Where an artifact that was asked for goes when it arrives.
#[derive(Debug, PartialEq)]
pub(super) enum Landing {
    /// Nothing asked through this machine: it shows, as before.
    Unasked,
    /// On screen: the scope that asked for it shows. `restore` when it reopens what the scope showed before.
    Here { restore: bool, block: Block },
    /// Parked for the scope that asked for it: the person went elsewhere meanwhile.
    Elsewhere { scope: String, block: Block },
}

/// Each scope's artifact. `T` is a parked one.
pub(super) struct ArtifactSlots<T> {
    /// The scope on screen, whose artifact is the Workspace's `page`; None before the first frame.
    shown: Option<String>,
    /// The other scopes' artifacts.
    parked: HashMap<String, T>,
    /// The artifacts asked for, oldest first, until each arrives.
    requests: VecDeque<Request>,
    /// The next switch takes the shown artifact along.
    carry: bool,
}

impl<T> Default for ArtifactSlots<T> {
    fn default() -> Self {
        ArtifactSlots {
            shown: None,
            parked: HashMap::new(),
            requests: VecDeque::new(),
            carry: false,
        }
    }
}

impl<T> ArtifactSlots<T> {
    /// The screen now shows scope `to`.
    pub(super) fn switch(&mut self, to: &str) -> Switch<T> {
        if self.shown.as_deref() == Some(to) {
            return Switch::Same;
        }
        let from = self.shown.replace(to.to_string());
        if from.is_none() || std::mem::take(&mut self.carry) {
            // What the new scope held is replaced by what came along.
            self.parked.remove(to);
            return Switch::Keep;
        }
        Switch::Swap {
            from,
            back: self.parked.remove(to),
        }
    }

    /// Park `slot` as scope `scope`'s artifact, replacing what it held.
    pub(super) fn park(&mut self, scope: String, slot: T) {
        self.parked.insert(scope, slot);
    }

    /// The shown scope asked Gateway for the artifact at `path`, for card `block`. `restore`: to show again what it
    /// showed before.
    pub(super) fn request(&mut self, path: String, restore: bool, block: Block) {
        if let Some(scope) = self.shown.clone() {
            self.requests.push_back(Request {
                path,
                scope,
                restore,
                block,
            });
        }
    }

    /// The artifact at `path` arrived: where it goes. The oldest request for it is the one answered.
    pub(super) fn land(&mut self, path: &str) -> Landing {
        let request = self
            .requests
            .iter()
            .position(|request| request.path == path)
            .and_then(|at| self.requests.remove(at));
        match request {
            None => Landing::Unasked,
            Some(Request { scope, block, .. }) if self.shown.as_deref() != Some(scope.as_str()) => {
                Landing::Elsewhere { scope, block }
            }
            Some(Request { restore, block, .. }) => Landing::Here { restore, block },
        }
    }

    /// An artifact asked for did not open. A failure names no path, so the oldest request goes.
    pub(super) fn cancel(&mut self) {
        self.requests.pop_front();
    }

    /// The next switch takes the shown artifact to the new scope.
    pub(super) fn carry(&mut self) {
        self.carry = true;
    }

    /// Whether `scope` holds a parked artifact.
    #[cfg(test)]
    pub(super) fn holds(&self, scope: &str) -> bool {
        self.parked.contains_key(scope)
    }

    /// Another sign-in: nothing parked or asked for is this one's. The scope on screen stays, as the screen does.
    pub(super) fn clear(&mut self) {
        self.parked.clear();
        self.requests.clear();
        self.carry = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtifactSlots, Landing, Switch};

    fn card(id: &str) -> super::Block {
        Some((id.into(), 1))
    }

    #[test]
    fn the_first_scope_keeps_what_is_on_screen() {
        let mut slots = ArtifactSlots::<&str>::default();
        assert_eq!(slots.switch("a"), Switch::Keep);
        assert_eq!(slots.switch("a"), Switch::Same);
    }

    #[test]
    fn each_scope_gets_back_its_own_artifact() {
        let mut slots = ArtifactSlots::default();
        slots.switch("a");
        // A shows page 1; the person goes to B, which never had one.
        assert_eq!(
            slots.switch("b"),
            Switch::Swap {
                from: Some("a".into()),
                back: None
            }
        );
        slots.park("a".into(), "page 1");
        // B shows page 2; back to A, which gets page 1 back.
        assert_eq!(
            slots.switch("a"),
            Switch::Swap {
                from: Some("b".into()),
                back: Some("page 1")
            }
        );
        slots.park("b".into(), "page 2");
        assert!(!slots.holds("a"), "A's artifact is on screen, not parked");
        assert_eq!(
            slots.switch("b"),
            Switch::Swap {
                from: Some("a".into()),
                back: Some("page 2")
            }
        );
    }

    #[test]
    fn an_answer_lands_with_the_scope_that_asked_for_it() {
        let mut slots = ArtifactSlots::<&str>::default();
        slots.switch("a");
        slots.request("/p1".into(), false, card("p1"));
        assert_eq!(
            slots.land("/p1"),
            Landing::Here {
                restore: false,
                block: card("p1")
            }
        );

        slots.request("/p1".into(), false, card("p1"));
        slots.switch("b");
        assert_eq!(
            slots.land("/p1"),
            Landing::Elsewhere {
                scope: "a".into(),
                block: card("p1")
            },
            "the person left A while it loaded"
        );
        assert_eq!(slots.land("/p1"), Landing::Unasked, "an answer lands once");
    }

    #[test]
    fn a_restore_does_not_count_as_a_new_artifact() {
        let mut slots = ArtifactSlots::<&str>::default();
        slots.switch("a");
        slots.request("/p1".into(), true, None);
        assert_eq!(
            slots.land("/p1"),
            Landing::Here {
                restore: true,
                block: None
            }
        );
    }

    #[test]
    fn answers_find_their_request_in_whatever_order_they_arrive() {
        let mut slots = ArtifactSlots::<&str>::default();
        slots.switch("a");
        slots.request("/p1".into(), false, card("p1"));
        slots.switch("b");
        slots.request("/p2".into(), true, card("p2"));
        assert_eq!(
            slots.land("/p2"),
            Landing::Here {
                restore: true,
                block: card("p2")
            }
        );
        assert_eq!(
            slots.land("/p1"),
            Landing::Elsewhere {
                scope: "a".into(),
                block: card("p1")
            }
        );
    }

    #[test]
    fn an_answer_nobody_recorded_shows_and_leaves_the_others_waiting() {
        let mut slots = ArtifactSlots::<&str>::default();
        slots.switch("a");
        slots.request("/p1".into(), false, None);
        slots.switch("b");
        // A link in an answer asks Gateway without a record.
        assert_eq!(slots.land("/linked"), Landing::Unasked);
        assert_eq!(
            slots.land("/p1"),
            Landing::Elsewhere {
                scope: "a".into(),
                block: None
            }
        );
    }

    #[test]
    fn a_failed_request_lands_nowhere() {
        let mut slots = ArtifactSlots::<&str>::default();
        slots.switch("a");
        slots.request("/p1".into(), false, None);
        slots.cancel();
        slots.switch("b");
        assert_eq!(slots.land("/p1"), Landing::Unasked);
    }

    #[test]
    fn a_carried_artifact_replaces_the_new_scopes() {
        let mut slots = ArtifactSlots::default();
        slots.switch("library");
        slots.switch("session");
        slots.park("library".into(), "old");
        slots.switch("library");
        slots.park("session".into(), "session's own");
        slots.carry();
        assert_eq!(slots.switch("session"), Switch::Keep);
        assert!(!slots.holds("session"), "the carried artifact replaced it");
        // Only the next switch carries.
        assert_eq!(
            slots.switch("library"),
            Switch::Swap {
                from: Some("session".into()),
                back: None
            }
        );
    }

    #[test]
    fn another_sign_in_forgets_every_parked_artifact() {
        let mut slots = ArtifactSlots::default();
        slots.switch("a");
        slots.switch("b");
        slots.park("a".into(), "page");
        slots.request("/p1".into(), false, None);
        slots.clear();
        assert!(!slots.holds("a"));
        assert_eq!(slots.land("/p1"), Landing::Unasked);
        assert_eq!(
            slots.switch("a"),
            Switch::Swap {
                from: Some("b".into()),
                back: None
            }
        );
    }
}
