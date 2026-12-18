//! The queue rows of messages on their way to another machine. The outbox they come from is
//! `nexus_desktop_sessions::outgoing`; these are its tests through the view.

pub(super) use nexus_desktop_sessions::outgoing::Place;

/// What the one-check receipt of a message on its way says, and its tooltip.
pub(super) const WAITING_WORDS: &str = "Waiting for the machine";
pub(super) const NOT_READ_YET: &str = "The machine is starting. The message goes to the session once it is up.";

#[cfg(test)]
#[path = "cloud_outgoing_tests.rs"]
mod view_tests;
