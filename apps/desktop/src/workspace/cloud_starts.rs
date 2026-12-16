//! The cloud sessions this window starts now. A machine takes a while to come up, so a start goes on by itself: the
//! person opens other sessions and starts more, here or in the cloud, and a click on its row goes back to it.
//!
//! One that failed stays too, with its messages, until the person tries again, edits it or ends it.
//!
//! A session that was made keeps its first message here until its machine records it: a person who looked at another
//! session meanwhile finds the message, not an empty session.
//!
//! Each start goes by its draft view's id (`draft-N`), which its answer names (`CodeEvent::Created`, `StartFailed`).

use std::time::Instant;

use gpui_kit::{Context, SharedString, Window};

use super::code_view::CodeView;
use super::{View, Workspace};
use crate::cloud::{CloudStart, words};
use crate::i18n::tr;
use crate::project_groups::Home;

pub(super) struct Starting {
    pub draft: String,
    pub start: CloudStart,
    /// The plain project New session was opened in: the session is filed there once it is made.
    pub home: Option<Home>,
    /// When it began: its clock goes on while its view is closed.
    pub since: Instant,
    /// Why it failed; None while it goes on.
    pub failed: Option<SharedString>,
}

#[derive(Default)]
pub(super) struct CloudStarts {
    /// Newest first.
    going: Vec<Starting>,
    /// The sessions made, by id, whose first message their transcript does not have yet.
    made: Vec<(String, Starting)>,
}

impl Starting {
    /// A view of it under `id`, with its first message and what it does now.
    fn view(&self, id: &str, window: &mut Window, cx: &mut Context<Workspace>) -> CodeView {
        let mut view = super::code_view::pending_code_view(self.start.new.clone(), window, cx);
        view.id = id.to_string();
        view.working_since = self.failed.is_none().then_some(self.since);
        if let Some(pending) = &mut view.pending {
            pending.cloud = Some(self.start.clone());
            pending.failed = self.failed.clone();
        }
        view
    }
}

impl CloudStarts {
    pub fn add(&mut self, starting: Starting) {
        self.take(&starting.draft);
        self.going.insert(0, starting);
    }

    /// Whether `draft` still starts: its answer is to come.
    pub fn going(&self, draft: &str) -> bool {
        self.going.iter().any(|one| one.draft == draft && one.failed.is_none())
    }

    /// They belong to one account: another one has none of them.
    pub fn clear(&mut self) {
        self.going.clear();
        self.made.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = &Starting> {
        self.going.iter()
    }

    /// The start `draft` names, once it was answered or goes back to New session.
    pub fn take(&mut self, draft: &str) -> Option<Starting> {
        let ix = self.going.iter().position(|one| one.draft == draft)?;
        Some(self.going.remove(ix))
    }

    /// The start that makes `session`, once the session was ended.
    pub fn take_session(&mut self, session: &str) -> Option<Starting> {
        self.recorded(session);
        let ix = self.going.iter().position(|one| one.start.is_session(session))?;
        Some(self.going.remove(ix))
    }

    /// `started` made `session`: its first message shows there until its machine records it.
    pub fn made(&mut self, session: &str, started: Starting) {
        self.recorded(session);
        self.made.push((session.to_string(), started));
    }

    /// The transcript of `session` has its first message, or the session is gone.
    pub fn recorded(&mut self, session: &str) {
        self.made
            .retain(|(id, one)| id != session && !one.start.is_session(session));
    }

    /// The view of `session`, made here, with its first message. None once its transcript has it.
    pub fn made_view(
        workspace: &Workspace,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Option<CodeView> {
        let made = &workspace.cloud_ui.starts.made;
        let (_, one) = made
            .iter()
            .find(|(id, one)| id == session || one.start.is_session(session))?;
        Some(one.view(session, window, cx))
    }

    /// Opens the view of the start `id` names: its draft, or the session it makes. Its messages still wait there.
    /// False when no start here has that id.
    pub fn reopen(workspace: &mut Workspace, id: &str, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
        let starts = &workspace.cloud_ui.starts;
        let Some(one) = starts.iter().find(|one| one.draft == id || one.start.is_session(id)) else {
            return false;
        };
        if matches!(&workspace.view, View::Code(view) if view.id == one.draft) || !workspace.navigation_allowed() {
            return true;
        }
        let view = one.view(&one.draft, window, cx);
        let title = words::session_title(&one.start.new.text);
        workspace.reset_chat(cx);
        workspace.open_chat.edit_head(cx, |head| head.set_title(title.into()));
        workspace.set_view(View::Code(view), cx);
        workspace.sync_draft(window, cx);
        workspace.focus_composer(window, cx);
        cx.notify();
        true
    }
}

/// What the notice says when a start fails with another session open.
pub(super) fn failed_text(title: &str, error: &str) -> String {
    tr("“{title}” didn't start. {error}")
        .replace("{title}", title)
        .replace("{error}", error)
}

#[cfg(test)]
#[path = "cloud_starts_tests.rs"]
mod tests;
