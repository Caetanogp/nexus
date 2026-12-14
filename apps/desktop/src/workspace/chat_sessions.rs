//! The chat list: the chats the sidebar's Sessions rows show, whether the list came back, and the chats in the
//! "Archived" group. Gateway's answers and the window's own changes (a new chat, a rename, an archive, a delete) go
//! through the methods here, so the list has one owner.
//!
//! The list is its own entity (`ChatList`): a change through `edit` sends `ChatSessionsEvent::Changed`, so a view
//! that shows the chats can follow it without the whole window drawing again. The window follows it for now.

use std::sync::Arc;

use gpui_kit::{App, AppContext, Context, Entity, EventEmitter, SharedString, Subscription};

use crate::model::SessionSummary;

#[derive(Default)]
pub(super) struct ChatSessions {
    /// The account's chats, newest first. Shared, so a draw can hold them while it changes other state.
    list: Arc<Vec<SessionSummary>>,
    /// Whether the list came back once; until then the sidebar shows placeholders.
    loaded: bool,
    /// Why the last read of the list failed.
    error: Option<SharedString>,
    /// What the sidebar's "Archived" group holds: `None` until it is read.
    archived: Option<Result<Arc<Vec<SessionSummary>>, String>>,
}

impl ChatSessions {
    /// The chats, newest first.
    pub(super) fn list(&self) -> &[SessionSummary] {
        &self.list
    }

    /// The chats, newest first, as a handle that outlives a read of the list.
    pub(super) fn rows(&self) -> Arc<Vec<SessionSummary>> {
        self.list.clone()
    }

    /// The chat with this id, when the list has it.
    pub(super) fn find(&self, id: &str) -> Option<&SessionSummary> {
        self.list.iter().find(|session| session.id == id)
    }

    pub(super) fn loaded(&self) -> bool {
        self.loaded
    }

    pub(super) fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /// Gateway's answer to a read of the list. A failed read keeps the chats already shown.
    pub(super) fn load_result(&mut self, answer: Result<Vec<SessionSummary>, String>) {
        self.loaded = true;
        match answer {
            Ok(sessions) => {
                self.list = Arc::new(sessions);
                self.error = None;
            }
            Err(error) => self.error = Some(error.into()),
        }
    }

    /// Tests: put these chats on the list as they are, without a read.
    #[cfg(test)]
    pub(super) fn set_list(&mut self, sessions: Vec<SessionSummary>) {
        self.list = Arc::new(sessions);
    }

    /// A chat made in this window. It leads the list until the next read.
    pub(super) fn add_first(&mut self, session: SessionSummary) {
        Arc::make_mut(&mut self.list).insert(0, session);
    }

    /// A chat a run named off screen. It leads the list unless the list has it already.
    pub(super) fn add_if_new(&mut self, session: SessionSummary) {
        if self.find(&session.id).is_none() {
            self.add_first(session);
        }
    }

    /// Show a new title on the chat's row.
    pub(super) fn rename(&mut self, id: &str, title: &str) {
        if let Some(row) = Arc::make_mut(&mut self.list)
            .iter_mut()
            .find(|session| session.id == id)
        {
            row.title = title.to_string();
        }
    }

    /// Take the chat off the list (archived or deleted).
    pub(super) fn remove(&mut self, id: &str) {
        Arc::make_mut(&mut self.list).retain(|session| session.id != id);
    }

    /// The archived chats: `None` until read, else the read's answer.
    pub(super) fn archived(&self) -> Option<&Result<Arc<Vec<SessionSummary>>, String>> {
        self.archived.as_ref()
    }

    /// Keep the answer to a read of the archived chats.
    pub(super) fn set_archived(&mut self, answer: Result<Vec<SessionSummary>, String>) {
        self.archived = Some(answer.map(Arc::new));
    }
}

/// What the chat list says when it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChatSessionsEvent {
    /// The chats, the archived chats or the list's read state changed.
    Changed,
}

impl EventEmitter<ChatSessionsEvent> for ChatSessions {}

/// The window's handle on the chat list: the entity and the window's subscription to its changes.
pub(super) struct ChatList {
    entity: Entity<ChatSessions>,
    _changed: Subscription,
}

impl ChatList {
    /// An empty list. `on_change` runs in the window after each change.
    pub(super) fn new<V: 'static>(cx: &mut Context<V>, on_change: impl Fn(&mut V, &mut Context<V>) + 'static) -> Self {
        let entity = cx.new(|_| ChatSessions::default());
        let changed = cx.subscribe(&entity, move |this, _, _: &ChatSessionsEvent, cx| on_change(this, cx));
        Self {
            entity,
            _changed: changed,
        }
    }

    /// The list as it is now.
    pub(super) fn state<'a>(&self, cx: &'a App) -> &'a ChatSessions {
        self.entity.read(cx)
    }

    /// The chats, newest first, as a handle a draw can hold while it changes other state.
    pub(super) fn rows(&self, cx: &App) -> Arc<Vec<SessionSummary>> {
        self.entity.read(cx).rows()
    }

    /// The archived chats as `ChatSessions::archived` gives them, as a handle a draw can hold.
    pub(super) fn archived_rows(&self, cx: &App) -> Option<Result<Arc<Vec<SessionSummary>>, String>> {
        self.entity.read(cx).archived().cloned()
    }

    /// Change the list. It sends `ChatSessionsEvent::Changed` and draws its observers again.
    pub(super) fn edit<R>(&self, cx: &mut App, change: impl FnOnce(&mut ChatSessions) -> R) -> R {
        self.entity.update(cx, |sessions, cx| {
            let result = change(sessions);
            cx.emit(ChatSessionsEvent::Changed);
            cx.notify();
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: id.into(),
            day: None,
            at_ms: None,
        }
    }

    fn ids(sessions: &ChatSessions) -> Vec<&str> {
        sessions.list().iter().map(|session| session.id.as_str()).collect()
    }

    struct Host {
        list: ChatList,
        changes: usize,
    }

    #[gpui_kit::test]
    fn an_edit_tells_the_window_and_a_held_draw_keeps_its_rows(cx: &mut gpui_kit::TestAppContext) {
        let host = cx.new(|cx| Host {
            list: ChatList::new(cx, |host: &mut Host, _| host.changes += 1),
            changes: 0,
        });
        let held = host.update(cx, |host, cx| {
            host.list.edit(cx, |sessions| sessions.load_result(Ok(vec![chat("a")])));
            host.list.rows(cx)
        });
        cx.run_until_parked();
        host.update(cx, |host, cx| {
            assert_eq!(host.changes, 1, "one edit, one change");
            host.list.edit(cx, |sessions| sessions.add_first(chat("new")));
            assert_eq!(ids(host.list.state(cx)), ["new", "a"]);
        });
        cx.run_until_parked();
        host.read_with(cx, |host, _| assert_eq!(host.changes, 2));
        assert_eq!(held.len(), 1, "rows a draw held stay as they were");
    }

    #[test]
    fn a_failed_read_keeps_the_chats_shown() {
        let mut sessions = ChatSessions::default();
        assert!(!sessions.loaded());
        sessions.load_result(Ok(vec![chat("a"), chat("b")]));
        assert!(sessions.loaded() && sessions.error().is_none());
        sessions.load_result(Err("offline".into()));
        assert_eq!(ids(&sessions), ["a", "b"]);
        assert_eq!(sessions.error().map(|error| error.as_ref()), Some("offline"));
        sessions.load_result(Ok(vec![chat("c")]));
        assert_eq!(ids(&sessions), ["c"]);
        assert!(sessions.error().is_none());
    }

    #[test]
    fn a_new_chat_leads_and_a_removed_one_leaves() {
        let mut sessions = ChatSessions::default();
        sessions.load_result(Ok(vec![chat("a"), chat("b")]));
        sessions.add_first(chat("new"));
        assert_eq!(ids(&sessions), ["new", "a", "b"]);
        sessions.add_if_new(chat("a"));
        sessions.add_if_new(chat("run"));
        assert_eq!(ids(&sessions), ["run", "new", "a", "b"]);
        sessions.rename("a", "Renamed");
        assert_eq!(sessions.find("a").map(|row| row.title.as_str()), Some("Renamed"));
        sessions.rename("missing", "Nothing");
        sessions.remove("a");
        assert_eq!(ids(&sessions), ["run", "new", "b"]);
        assert!(sessions.archived().is_none());
        sessions.set_archived(Ok(vec![chat("old")]));
        assert!(matches!(sessions.archived(), Some(Ok(chats)) if chats.len() == 1));
    }
}
