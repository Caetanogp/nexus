//! The open Code session's small states: a session still being made (`Pending`), a rewind waiting on its confirmation
//! (`Rewinding`), a message edited in place (`Editing`) and "Restore to here" (`Restoring`). The app's `CodeView` holds
//! one of each, or none.

use gpui_kit::component::input::TextareaState;
use gpui_kit::*;
use nexus_desktop_composer::message_editor;
use nexus_desktop_sessions::code_run::NewSession;
use nexus_desktop_sessions::transcript_reading::MovedFrom;

/// A session sent from New session that the runner is still making (`new-session.tsx`'s launch): the view opens at
/// once under a draft id, shows the message, and takes the session's id when it is made.
pub struct Pending {
    pub new: NewSession,
    /// Preview handles pass to the stored message when its event arrives.
    pub images: std::sync::Arc<Vec<nexus_desktop_sessions::code_media::ToolImage>>,
    /// Why the session could not be made; the view offers Try again and Edit.
    pub failed: Option<SharedString>,
    /// Set when the session implements another one's plan: once it is made, the planning session is told to stop.
    pub moved_from: Option<MovedFrom>,
    /// A cloud session (the app's `cloud_view.rs`): its machine comes up first, under the message.
    pub cloud: Option<nexus_desktop_sessions::cloud::CloudStart>,
}

/// The rewind a person asked for on one of their messages, waiting on their confirmation or on the store.
pub struct Rewinding {
    /// The message's event.
    pub seq: i64,
    pub busy: bool,
    pub error: Option<SharedString>,
}

/// A message being edited in place (`user-message.tsx`'s editor): sending rewinds to before it and sends the new text.
pub struct Editing {
    /// The message's event.
    pub seq: i64,
    pub input: Entity<TextareaState>,
    /// The message's images, then what the person adds or removes while editing.
    pub attachments: message_editor::EditAttachments,
    pub phase: message_editor::Phase,
    pub error: Option<SharedString>,
    _subscription: Subscription,
    /// Stop and send's wait for the stopped turn to end. It goes with the editor.
    _stop: Option<Task<()>>,
}

impl Editing {
    /// An editor open on message `seq`, its text in `input`; `subscription` follows the text box and goes with it.
    pub fn new(
        seq: i64,
        input: Entity<TextareaState>,
        attachments: message_editor::EditAttachments,
        subscription: Subscription,
    ) -> Self {
        Self {
            seq,
            input,
            attachments,
            phase: message_editor::Phase::Open,
            error: None,
            _subscription: subscription,
            _stop: None,
        }
    }

    /// Keep Stop and send's wait for the stopped turn with the editor: closing it drops the wait.
    pub fn hold_stop(&mut self, wait: Task<()>) {
        self._stop = Some(wait);
    }

    /// Whether Send has nothing to send yet: no text and no attachment, or an attach still being read.
    pub fn empty(&self, cx: &gpui_kit::App) -> bool {
        let held = &self.attachments;
        !message_editor::can_send(&self.input.read(cx).value(), held.count(), held.attaching, false)
    }
}

/// Where "Restore to here"'s confirmation is (`revert.ts`'s `Step`): counting the files, ready, restoring, or failed.
#[derive(Debug, Clone, PartialEq)]
pub enum RestoreStep {
    Counting,
    Ready(u32),
    Restoring(u32),
    Failed(SharedString),
}

/// "Restore to here" asked on the turn ending at event `turn`, its confirmation showing under the turn's line.
pub struct Restoring {
    pub turn: i64,
    pub step: RestoreStep,
    /// Which opening this is: a count from an earlier one, answering late, is not this one's.
    pub ask: u64,
}
