//! A message sent to the open Code session shows at once, before the session logs it. The workbench can wait seconds
//! before it writes the message to the log: for the session's earlier sends, its attachments, a stopping agent or the
//! checkpoints of its subsessions. Meanwhile the message draws in the transcript where it will land, and the now line
//! under it says "Sending…" with its clock running from the send, or names the step the workbench says the message
//! waits on (`wb:send_step`). When the log has the message, the logged row takes
//! its place; when the turn begins, the same line goes on as the agent's (`render_working`). A refused message goes
//! back to the composer (`CodeEvent::Unsent`).
//!
//! The messages on their way are the ones the outbox (`nexus_desktop_sessions::outgoing`) keeps for every send, each
//! ended by the answer that names its id, and drawn by one bubble
//! (`render_outgoing_message`). While a cloud machine wakes for them, each shows where it was placed when sent: the one
//! that starts the next turn in the transcript with one check, the rest on the queue over the composer
//! (`render_code_on_queue`); cloud startup has its own status line. While a turn runs, a message joins it or waits
//! behind it, and the queue shows it there once logged: no bubble, and the line already speaks.

use nexus_desktop_sessions::now_line::send_step_words;
use nexus_workbench::send_step::Step;

use crate::code::Block;
use crate::outgoing::{Outgoing, Place};

/// What the now line says while a message is on its way to the session and waits on nothing the workbench named.
const SENDING: &str = "Sending…";

/// What the now line says while a message is on its way: the step it waits on (`wb:send_step`), else "Sending…".
pub(super) fn words(step: Option<&Step>) -> String {
    step.map_or_else(|| SENDING.to_string(), send_step_words)
}

/// Whether the session's messages on their way start the now line: not while a cloud machine wakes for them (its
/// startup line speaks), nor while a turn runs (the message joins it or queues behind it).
pub(super) fn in_transcript(delivering: bool, running: bool) -> bool {
    !delivering && !running
}

/// Session `session`'s messages that its log does not show yet and that draw at the transcript's end, oldest first.
/// While its cloud machine wakes (`delivering`), only those placed there ([`Place::Transcript`]); the queue shows the
/// rest. Otherwise all of them, unless a turn runs.
pub(super) fn shown_in_transcript<'a>(
    outgoing: &'a Outgoing,
    session: &str,
    blocks: &[Block],
    delivering: bool,
    running: bool,
) -> Vec<&'a str> {
    if delivering {
        outgoing.unseen_at(session, blocks, Place::Transcript)
    } else if in_transcript(delivering, running) {
        outgoing
            .unseen(session, blocks)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    } else {
        Vec::new()
    }
}

#[cfg(test)]
#[path = "pending_sends_tests.rs"]
mod tests;
