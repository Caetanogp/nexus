//! A Nexus sign-in that blocks an action (board P4 of "Desktop · Setup that blocks an action"): a setup line with Sign
//! in, and the blocked action goes on by itself after the sign-in. A Code session that could not start starts again;
//! the Assistant asks the message that was not sent again (`pages/agent/sign_in.rs`). A prompt link opened while
//! signed out waits in `pending_links` and opens with the next account (`open_prompt_link`).
//!
//! The line, its keys and the resume step are `setup::nexus_sign_in`. This file holds the workspace's side.

use gpui_kit::*;

use super::{View, Workspace};
pub(crate) use crate::setup::nexus_sign_in::{START_KEY, WAITS, line, resume_after_sign_in, start_needs_sign_in};
use crate::setup::{self, Fix, FixKey, SetupLine};

impl Workspace {
    /// The failed start's line, when a Nexus sign-in is what it lacks: Sign in, then Edit to change the message.
    pub(super) fn start_sign_in_line(&self, error: &str, cx: &mut Context<Self>) -> Option<SetupLine> {
        if !start_needs_sign_in(error) {
            return None;
        }
        let this = cx.entity().downgrade();
        let edit = Fix::act(move |window, cx| {
            if let Err(error) = this.update(cx, |workspace, cx| workspace.edit_pending(window, cx)) {
                eprintln!("nexus-desktop-gpui: edit the start: {error}");
            }
        });
        Some(line(START_KEY, Some(WAITS)).fix("Edit", edit))
    }

    /// The start of `draft` failed for want of a Nexus sign-in: it starts again after the sign-in, if its view is
    /// still open and still failed.
    pub(super) fn start_waits_for_sign_in(&mut self, draft: &str, error: &str, cx: &mut Context<Self>) {
        let key = FixKey::from(START_KEY);
        if !start_needs_sign_in(error) {
            return;
        }
        // One start waits at a time: the latest one.
        setup::forget(&key, cx);
        let this = cx.entity().downgrade();
        let draft = draft.to_string();
        setup::on_done(key, cx, move |window, cx| {
            let resumed = this.update(cx, |workspace, cx| {
                let failed = match &workspace.view {
                    View::Code(view) if view.id == draft => view.pending.as_ref().and_then(|p| p.failed.clone()),
                    _ => None,
                };
                if failed.is_some_and(|error| start_needs_sign_in(&error)) {
                    workspace.retry_pending(window, cx);
                }
            });
            if let Err(error) = resumed {
                eprintln!("nexus-desktop-gpui: start after sign-in: {error}");
            }
        });
    }

    /// An account was read: after a new sign-in (`Event::SignedIn`), what waited on it goes on.
    pub(super) fn account_after_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // After this update: what resumes updates the workspace itself.
        if std::mem::take(&mut self.setup.signed_in) {
            window.defer(cx, resume_after_sign_in);
        }
    }
}
