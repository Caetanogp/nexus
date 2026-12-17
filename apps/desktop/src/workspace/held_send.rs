//! Send pressed in a Code view while something the message needs is not ready yet: the service is still connecting, an
//! attachment is still being read, files of the last message are still sending, or the session is still starting.
//! Send is never ignored. The message stays in the composer with a note that says what it waits for, and it goes once
//! that clears (`held_send_check`), as a used-up budget or a missing key holds it (`limit_line.rs`, `no_key.rs`).
//! A hold belongs to the place it was pressed in: open another place and it is dropped, the text kept in its draft.

/// What a held message waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blocker {
    /// Signing in, or the background service is still connecting or stopping.
    Service,
    /// An attachment is still being read.
    Attaching,
    /// The files of the message before are still sending.
    Uploading,
    /// The session is still starting.
    Starting,
}

/// The note under the composer while the message waits.
pub(super) fn note(blocker: Blocker) -> &'static str {
    match blocker {
        Blocker::Service => "Sends once Code is connected.",
        Blocker::Attaching => "Sends once the attachment is read.",
        Blocker::Uploading => "Sends once the files before it finish sending.",
        Blocker::Starting => "Sends once the session opens.",
    }
}

/// The one held send of a window.
#[derive(Default)]
pub(super) struct HeldSend {
    held: Option<Held>,
}

#[derive(Debug, PartialEq)]
struct Held {
    /// The place Send was pressed in ([`place`]).
    place: String,
    /// Enter (after the turn) or Send now (into it).
    queued: bool,
}

/// What to do with a held send at one look.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Nothing is held.
    Idle,
    /// Still blocked: keep it.
    Wait,
    /// Another place is open: drop it. Its text stays in that place's draft.
    Drop,
    /// Nothing blocks: send it, `queued` as pressed.
    Send { queued: bool },
}

impl HeldSend {
    pub(super) fn hold(&mut self, place: String, queued: bool) {
        self.held = Some(Held { place, queued });
    }

    pub(super) fn clear(&mut self) {
        self.held = None;
    }

    pub(super) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// A new session's draft view took its session's id: the hold follows it.
    pub(super) fn renamed(&mut self, from: &str, to: &str) {
        if let Some(held) = &mut self.held
            && held.place == from
        {
            held.place = to.to_string();
        }
    }

    /// The step for the open place `place` while `blocked`. Drop and Send take the hold.
    pub(super) fn step(&mut self, place: Option<&str>, blocked: bool) -> Step {
        let Some(held) = &self.held else {
            return Step::Idle;
        };
        if place != Some(held.place.as_str()) {
            self.held = None;
            return Step::Drop;
        }
        if blocked {
            return Step::Wait;
        }
        let queued = held.queued;
        self.held = None;
        Step::Send { queued }
    }
}

#[cfg(test)]
#[path = "held_send_tests.rs"]
mod tests;
