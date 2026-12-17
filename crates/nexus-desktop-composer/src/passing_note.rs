//! A passing note: the answer to one action, such as a failed save, a refused retry or "Copied". It shows over the
//! composer for [`PASSING_NOTE_FOR`], then goes. A note that says what still holds (a send that waits for the person,
//! a machine offline, a sign-in) does not pass: set it with `ComposerFrame::set_note`, and it stays until the person
//! types or its state changes.

use std::time::Duration;

use gpui_kit::{App, SharedString};

use crate::ComposerFrame;

/// How long a passing note stays over the composer.
pub const PASSING_NOTE_FOR: Duration = Duration::from_secs(6);

impl ComposerFrame {
    /// Show `note` over the text for [`PASSING_NOTE_FOR`]. Another note set since, or the same note passed again,
    /// stays.
    pub fn pass_note(&self, note: impl Into<SharedString>, cx: &mut App) {
        let note = note.into();
        let turn = self.edit(cx, |composer, _| {
            composer.note = Some(note.clone());
            composer.passing += 1;
            composer.passing
        });
        let model = self.model.downgrade();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(PASSING_NOTE_FOR).await;
            let passed = model.update(cx, |composer, cx| {
                if composer.passing == turn && composer.note.as_ref() == Some(&note) {
                    composer.note = None;
                    cx.notify();
                }
            });
            if passed.is_err() {
                log::debug!("a passing note outlived its composer");
            }
        })
        .detach();
    }
}
