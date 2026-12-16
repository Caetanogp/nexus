//! The cloud sessions this window starts now. A machine takes a while to come up, so a start goes on by itself: the
//! person opens other sessions and starts more, here or in the cloud, and a click on its row goes back to it.
//!
//! One that failed stays too, with its messages, until the person tries again, edits it or ends it.
//!
//! Each start goes by its draft view's id (`draft-N`), which its answer names (`CodeEvent::Created`, `StartFailed`).

use gpui_kit::{Context, SharedString, Window};

use super::{View, Workspace};
use crate::cloud::{CloudStart, words};
use crate::i18n::tr;
use crate::project_groups::Home;

pub(super) struct Starting {
    pub draft: String,
    pub start: CloudStart,
    /// The plain project New session was opened in: the session is filed there once it is made.
    pub home: Option<Home>,
    /// Why it failed; None while it goes on.
    pub failed: Option<SharedString>,
}

/// Newest first.
#[derive(Default)]
pub(super) struct CloudStarts(Vec<Starting>);

impl CloudStarts {
    pub fn add(&mut self, starting: Starting) {
        self.take(&starting.draft);
        self.0.insert(0, starting);
    }

    /// Whether `draft` still starts: its answer is to come.
    pub fn going(&self, draft: &str) -> bool {
        self.0.iter().any(|one| one.draft == draft && one.failed.is_none())
    }

    /// They belong to one account: another one has none of them.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = &Starting> {
        self.0.iter()
    }

    /// The start `draft` names, once it was answered or goes back to New session.
    pub fn take(&mut self, draft: &str) -> Option<Starting> {
        let ix = self.0.iter().position(|one| one.draft == draft)?;
        Some(self.0.remove(ix))
    }

    /// The start that makes `session`, once the session was ended.
    pub fn take_session(&mut self, session: &str) -> Option<Starting> {
        let ix = self.0.iter().position(|one| one.start.is_session(session))?;
        Some(self.0.remove(ix))
    }

    /// Opens the view of the start `id` names: its draft, or the session it makes. Its messages still wait there.
    /// False when no start here has that id.
    pub fn reopen(workspace: &mut Workspace, id: &str, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
        let starts = &workspace.cloud_ui.starts;
        let Some(one) = starts.iter().find(|one| one.draft == id || one.start.is_session(id)) else {
            return false;
        };
        let (draft, start, failed) = (one.draft.clone(), one.start.clone(), one.failed.clone());
        if matches!(&workspace.view, View::Code(view) if view.id == draft) || !workspace.navigation_allowed() {
            return true;
        }
        let mut view = super::code_view::pending_code_view(start.new.clone(), window, cx);
        view.id = draft;
        let title = words::session_title(&start.new.text);
        if failed.is_some() {
            view.working_since = None;
        }
        if let Some(pending) = &mut view.pending {
            pending.cloud = Some(start);
            pending.failed = failed;
        }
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
