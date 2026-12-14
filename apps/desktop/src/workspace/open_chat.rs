//! The open chat, in two parts.
//!
//! - Its head, [`ChatHead`], says which chat is open: its id, the title over the main area, and whether it is
//!   archived. It is its own entity behind [`OpenChatHead`]: a change through `edit_head` sends
//!   [`ChatHeadEvent::Changed`], so a view can follow the open chat without the whole window drawing again.
//! - Its transcript's entries and the id the next entry takes are an entity too, [`ChatEntries`]. An entry can change
//!   in place (`edit_entries`), but entries come and go only through [`OpenChat`]'s methods, and each new one takes
//!   its id from [`OpenChat::next_id`], so an entry keeps its animation and hover group when others come and go.
//!   Each of those methods notifies the entries, so the transcript view (`transcript/view.rs`) draws again when they
//!   change. Taking an id (`next_id`, `taken_up_to`) changes nothing shown, so it does not.

use gpui_kit::{App, AppContext, Context, Entity, EventEmitter, SharedString, Subscription};

use super::transcript::Entry;

/// Which chat is open: its id, the title over the main area, and whether it is archived.
#[derive(Default, Clone, PartialEq)]
pub(super) struct ChatHead {
    /// The open chat's id; `None` is a new chat, made on its first message. Shared, so `edit`'s before/after
    /// compare costs no allocation.
    id: Option<SharedString>,
    /// The title over the main area: the open chat's, or the name of the session or page shown in its place.
    title: SharedString,
    archived: bool,
}

impl ChatHead {
    /// No chat open yet, under this title.
    pub(super) fn new(title: SharedString) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }

    /// The open chat's id; `None` is a new chat (or no chat is shown).
    pub(super) fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Whether `id` is the open chat.
    pub(super) fn is(&self, id: &str) -> bool {
        self.id.as_deref() == Some(id)
    }

    /// The title over the main area.
    pub(super) fn title(&self) -> &SharedString {
        &self.title
    }

    /// Show this chat (`None`: a new one) under this title.
    pub(super) fn show(&mut self, id: Option<String>, title: SharedString) {
        self.id = id.map(SharedString::from);
        self.title = title;
    }

    /// The new chat was made: it has this id now.
    pub(super) fn made(&mut self, id: String) {
        self.id = Some(id.into());
    }

    /// No chat is open: no id and no title.
    pub(super) fn leave(&mut self) {
        self.id = None;
        self.title = SharedString::default();
    }

    /// Put this title over the main area (a rename, or a session or page shown in the chat's place). Gives back
    /// the title it replaces.
    pub(super) fn set_title(&mut self, title: SharedString) -> SharedString {
        std::mem::replace(&mut self.title, title)
    }

    pub(super) fn archived(&self) -> bool {
        self.archived
    }

    pub(super) fn set_archived(&mut self, archived: bool) {
        self.archived = archived;
    }
}

/// What the open chat's head says when it changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChatHeadEvent {
    /// The open chat, its title or its archived state changed.
    Changed,
}

impl EventEmitter<ChatHeadEvent> for ChatHead {}

/// The window's handle on the open chat's head: the entity and the window's subscription to its changes.
pub(super) struct OpenChatHead {
    entity: Entity<ChatHead>,
    _changed: Subscription,
}

impl OpenChatHead {
    /// No chat open yet, under this title. `on_change` runs in the window after each change.
    pub(super) fn new<V: 'static>(
        title: SharedString,
        cx: &mut Context<V>,
        on_change: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Self {
        let entity = cx.new(|_| ChatHead::new(title));
        let changed = cx.subscribe(&entity, move |this, _, _: &ChatHeadEvent, cx| on_change(this, cx));
        Self {
            entity,
            _changed: changed,
        }
    }

    /// The head as it is now.
    pub(super) fn state<'a>(&self, cx: &'a App) -> &'a ChatHead {
        self.entity.read(cx)
    }

    /// Change the head. When it ends up different, it sends `ChatHeadEvent::Changed` and draws its observers
    /// again; an edit that leaves it as it was (a stream showing the same chat again) sends nothing.
    pub(super) fn edit<R>(&self, cx: &mut App, change: impl FnOnce(&mut ChatHead) -> R) -> R {
        self.entity.update(cx, |head, cx| {
            let before = head.clone();
            let result = change(head);
            if *head != before {
                cx.emit(ChatHeadEvent::Changed);
                cx.notify();
            }
            result
        })
    }
}

/// The open chat's transcript entries, and the last id given to one. Background chats take their ids from here too,
/// so ids never repeat in a window.
#[derive(Default)]
pub(super) struct ChatEntries {
    entries: Vec<Entry>,
    next_entry: usize,
}

impl ChatEntries {
    pub(super) fn list(&self) -> &[Entry] {
        &self.entries
    }

    fn next_id(&mut self) -> usize {
        self.next_entry += 1;
        self.next_entry
    }
}

/// The open chat: its head and its transcript's entries, each an entity.
pub(super) struct OpenChat {
    head: OpenChatHead,
    entries: Entity<ChatEntries>,
}

impl OpenChat {
    /// No chat open yet, under this title. `on_change` runs in the window after each change of the head.
    pub(super) fn new<V: 'static>(
        title: SharedString,
        cx: &mut Context<V>,
        on_change: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Self {
        Self {
            head: OpenChatHead::new(title, cx, on_change),
            entries: cx.new(|_| ChatEntries::default()),
        }
    }

    /// Which chat is open, its title and whether it is archived.
    pub(super) fn head<'a>(&self, cx: &'a App) -> &'a ChatHead {
        self.head.state(cx)
    }

    /// Change the head (see [`OpenChatHead::edit`]).
    pub(super) fn edit_head<R>(&self, cx: &mut App, change: impl FnOnce(&mut ChatHead) -> R) -> R {
        self.head.edit(cx, change)
    }

    /// The entries' entity, for a view that draws them while it holds them (`transcript/view.rs`).
    pub(super) fn entries_entity(&self) -> &Entity<ChatEntries> {
        &self.entries
    }

    pub(super) fn entries<'a>(&self, cx: &'a App) -> &'a [Entry] {
        self.entries.read(cx).list()
    }

    /// Change entries in place. Adding or removing one goes through the other methods.
    pub(super) fn edit_entries<R>(&self, cx: &mut App, change: impl FnOnce(&mut [Entry], &mut App) -> R) -> R {
        self.entries.update(cx, |entries, cx| {
            let result = change(&mut entries.entries, cx);
            cx.notify();
            result
        })
    }

    /// Change entries in place, and tell the transcript only when `change` says so. A change it does not tell must
    /// reach the screen another way, as a streamed answer's text view does (`transcript/view.rs`).
    pub(super) fn edit_entries_telling(&self, cx: &mut App, change: impl FnOnce(&mut [Entry], &mut App) -> bool) {
        self.entries.update(cx, |entries, cx| {
            if change(&mut entries.entries, cx) {
                cx.notify();
            }
        })
    }

    /// A new entry id, never given before in this window.
    pub(super) fn next_id(&self, cx: &mut App) -> usize {
        self.entries.update(cx, |entries, _| entries.next_id())
    }

    /// Ids up to `last` are taken elsewhere (a chat run kept off screen): the next one comes after them.
    pub(super) fn taken_up_to(&self, last: usize, cx: &mut App) {
        self.entries
            .update(cx, |entries, _| entries.next_entry = entries.next_entry.max(last));
    }

    /// Add an entry with a new id at the end.
    pub(super) fn push_new(&self, cx: &mut App, make: impl FnOnce(usize, &mut App) -> Entry) {
        self.entries.update(cx, |entries, cx| {
            let id = entries.next_id();
            entries.entries.push(make(id, cx));
            cx.notify();
        });
    }

    /// Add entries built elsewhere (with ids from `next_id`) at the end.
    pub(super) fn extend(&self, more: Vec<Entry>, cx: &mut App) {
        if more.is_empty() {
            return;
        }
        self.entries.update(cx, |entries, cx| {
            entries.entries.extend(more);
            cx.notify();
        });
    }

    /// Show these entries in place of the ones shown.
    pub(super) fn set_entries(&self, entries: Vec<Entry>, cx: &mut App) {
        self.entries.update(cx, |shown, cx| {
            shown.entries = entries;
            cx.notify();
        });
    }

    /// Take the entries out, for a chat that leaves the screen still running or kept built.
    pub(super) fn take_entries(&self, cx: &mut App) -> Vec<Entry> {
        self.entries.update(cx, |entries, cx| {
            cx.notify();
            std::mem::take(&mut entries.entries)
        })
    }

    /// Drop the entries from `len` on.
    pub(super) fn truncate(&self, len: usize, cx: &mut App) {
        self.entries.update(cx, |entries, cx| {
            entries.entries.truncate(len);
            cx.notify();
        });
    }

    pub(super) fn clear_entries(&self, cx: &mut App) {
        self.entries.update(cx, |entries, cx| {
            entries.entries.clear();
            cx.notify();
        });
    }

    /// Tests: give the next entries ids after `last`, as if `last` entries were made before.
    #[cfg(test)]
    pub(super) fn set_next_id(&self, last: usize, cx: &mut App) {
        self.entries.update(cx, |entries, _| entries.next_entry = last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Chat(OpenChat);

    #[gpui_kit::test]
    fn entry_ids_never_repeat(cx: &mut gpui_kit::TestAppContext) {
        let host = cx.new(|cx| Chat(OpenChat::new("New chat".into(), cx, |_: &mut Chat, _| {})));
        host.update(cx, |Chat(chat), cx| entry_ids_never_repeat_in(chat, cx));
    }

    fn entry_ids_never_repeat_in(chat: &mut OpenChat, cx: &mut App) {
        let ids = |chat: &OpenChat, cx: &App| chat.entries(cx).iter().map(|entry| entry.id).collect::<Vec<_>>();
        chat.push_new(cx, |id, _| Entry::user(id, "one".into()));
        chat.push_new(cx, |id, _| Entry::user(id, "two".into()));
        assert_eq!(ids(chat, cx), [1, 2]);
        // A run off screen made ids up to 7: the next one here is 8.
        chat.taken_up_to(7, cx);
        chat.taken_up_to(3, cx);
        assert_eq!(chat.next_id(cx), 8);
        chat.truncate(1, cx);
        chat.push_new(cx, |id, _| Entry::user(id, "three".into()));
        assert_eq!(ids(chat, cx), [1, 9]);
        // An entry changes in place and keeps its id.
        chat.edit_entries(cx, |entries, _| entries[1].text = "edited".into());
        assert_eq!(
            (chat.entries(cx)[1].id, chat.entries(cx)[1].text.as_ref()),
            (9, "edited")
        );
        let taken = chat.take_entries(cx);
        assert_eq!(taken.len(), 2);
        assert!(chat.entries(cx).is_empty());
        chat.push_new(cx, |id, _| Entry::user(id, "four".into()));
        assert_eq!(chat.entries(cx)[0].id, 10);
    }

    #[test]
    fn the_open_chat_owns_its_id_and_title() {
        let mut chat = ChatHead::new("New chat".into());
        assert_eq!((chat.id(), chat.title().as_ref()), (None, "New chat"));
        chat.show(Some("a".into()), "Plans".into());
        assert!(chat.is("a") && !chat.is("b"));
        // A rename that fails puts the old title back.
        let before = chat.set_title("Trip".into());
        chat.set_title(before);
        assert_eq!(chat.title().as_ref(), "Plans");
        chat.leave();
        assert_eq!((chat.id(), chat.title().as_ref()), (None, ""));
        chat.made("c".into());
        assert_eq!(chat.id(), Some("c"));
    }

    struct Host {
        head: OpenChatHead,
        changes: usize,
    }

    #[gpui_kit::test]
    fn an_edit_of_the_head_tells_the_window_only_when_it_changes(cx: &mut gpui_kit::TestAppContext) {
        let host = cx.new(|cx| Host {
            head: OpenChatHead::new("New chat".into(), cx, |host: &mut Host, _| host.changes += 1),
            changes: 0,
        });
        host.update(cx, |host, cx| {
            host.head.edit(cx, |head| head.show(Some("a".into()), "Plans".into()));
            assert!(host.head.state(cx).is("a"));
        });
        cx.run_until_parked();
        host.update(cx, |host, cx| {
            assert_eq!(host.changes, 1, "one edit, one change");
            host.head.edit(cx, |head| head.set_title("Trip".into()));
            host.head.edit(cx, |head| head.set_archived(true));
            // Showing the same chat again changes nothing, so it sends nothing.
            host.head.edit(cx, |head| head.set_archived(true));
        });
        cx.run_until_parked();
        host.read_with(cx, |host, cx| {
            assert_eq!(host.changes, 3, "the edit that changed nothing sent nothing");
            let head = host.head.state(cx);
            assert_eq!((head.title().as_ref(), head.archived()), ("Trip", true));
        });
    }

    struct Watcher {
        _entries_changed: Subscription,
    }

    #[gpui_kit::test]
    fn a_change_to_the_entries_tells_a_view_that_observes_them(cx: &mut gpui_kit::TestAppContext) {
        let host = cx.new(|cx| Chat(OpenChat::new("New chat".into(), cx, |_: &mut Chat, _| {})));
        let changes = std::rc::Rc::new(std::cell::Cell::new(0));
        let entries = host.read_with(cx, |host, _| host.0.entries_entity().clone());
        let seen = changes.clone();
        let _watcher = cx.new(|cx| Watcher {
            _entries_changed: cx.observe(&entries, move |_, _, _| seen.set(seen.get() + 1)),
        });
        let count = |cx: &mut gpui_kit::TestAppContext| {
            cx.run_until_parked();
            changes.get()
        };
        host.update(cx, |host, cx| {
            host.0.push_new(cx, |id, _| Entry::user(id, "one".into()))
        });
        assert_eq!(count(cx), 1, "a new entry");
        host.update(cx, |host, cx| {
            host.0.edit_entries(cx, |entries, _| entries[0].text = "edited".into())
        });
        assert_eq!(count(cx), 2, "an entry changed in place");
        host.update(cx, |host, cx| {
            host.0.next_id(cx);
            host.0.taken_up_to(5, cx);
        });
        assert_eq!(count(cx), 2, "taking an id shows nothing new");
        host.update(cx, |host, cx| host.0.extend(Vec::new(), cx));
        assert_eq!(count(cx), 2, "nothing added, nothing shown new");
        host.update(cx, |host, cx| {
            let id = host.0.next_id(cx);
            host.0.extend(vec![Entry::user(id, "two".into())], cx)
        });
        assert_eq!(count(cx), 3, "entries added at the end");
        host.update(cx, |host, cx| host.0.truncate(1, cx));
        assert_eq!(count(cx), 4, "entries dropped from the end");
        host.update(cx, |host, cx| {
            let taken = host.0.take_entries(cx);
            assert_eq!(taken.len(), 1);
        });
        assert_eq!(count(cx), 5, "the entries taken out");
        host.update(cx, |host, cx| {
            let id = host.0.next_id(cx);
            host.0.set_entries(vec![Entry::user(id, "three".into())], cx)
        });
        assert_eq!(count(cx), 6, "other entries shown in their place");
        host.update(cx, |host, cx| host.0.clear_entries(cx));
        assert_eq!(count(cx), 7, "the entries cleared");
    }
}
