//! Streamed answers (`wb:delta`), as the Nexus app's `workbench/store.ts` (`draft`) keeps them: the text of each message
//! the agent is still writing, by session, until the message's final `text` event lands and the transcript shows it.
//! The workbench sends a delta at most every 50 ms; it is never stored. This build's own runner (`code_run.rs`), the
//! background service and each server (`machines.rs`) hand their deltas and events here, and the open session's view
//! draws the text after its transcript (`workspace/code_view.rs`).
//!
//! A delta with an `offset` carries only what follows that many UTF-16 units of the text sent before. One that does
//! not fit what is held (the session opened mid-answer) drops that message's text: the final event brings it whole.
//! A sub-agent's text streams inside its own row, identified by the parent call and message id.

use std::collections::{HashMap, hash_map::Entry};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

use nexus_workbench::draft_boundary::{DraftBoundary, DraftTarget};
use nexus_workbench::event::{Delta, DeltaUpdate, WbEvent};

/// The text each session's messages have streamed so far, in the order they began.
#[derive(Debug, Default)]
pub struct Streams(HashMap<DraftStore, HashMap<String, SessionDrafts>>);

/// The transcript store that owns a thread ID.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DraftStore {
    Local,
    Machine(String),
}

impl DraftStore {
    pub fn from_machine(machine: Option<String>) -> Self {
        match machine {
            Some(id) => Self::Machine(id),
            None => Self::Local,
        }
    }
}

/// The producer whose drafts Desktop currently displays for a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftSource {
    InProcess,
    BackgroundService,
    Machine(String),
}

impl DraftSource {
    pub fn store(&self) -> DraftStore {
        match self {
            Self::InProcess | Self::BackgroundService => DraftStore::Local,
            Self::Machine(id) => DraftStore::Machine(id.clone()),
        }
    }
}

#[derive(Debug)]
struct SessionDrafts {
    source: DraftSource,
    messages: Vec<Draft>,
    prefix_revision: DraftPrefixRevision,
}

impl SessionDrafts {
    fn new(source: &DraftSource) -> Self {
        Self {
            source: source.clone(),
            messages: Vec::new(),
            prefix_revision: DraftPrefixRevision::default(),
        }
    }
}

/// Changes when the thread starts or replaces a draft prefix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DraftPrefixRevision(u64);

impl DraftPrefixRevision {
    fn next() -> Self {
        // Drafts can move between caches. Keep revisions unique across caches.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug)]
struct Draft {
    identity: DraftIdentity,
    text: String,
    /// Offsets count UTF-16 units. Keep the count so each suffix scans only its own text.
    utf16_len: u64,
}

/// The lead or child draft within a thread.
#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DraftIdentity {
    id: String,
    parent: Option<String>,
}

impl DraftIdentity {
    pub fn matches(&self, target: DraftTarget<'_>) -> bool {
        target.matches(&self.id, self.parent.as_deref())
    }
}

impl Draft {
    fn from_delta(delta: &Delta) -> Self {
        Self {
            identity: DraftIdentity {
                id: delta.id.clone(),
                parent: delta.parent.clone(),
            },
            text: delta.text.clone(),
            utf16_len: utf16_len(&delta.text),
        }
    }
}

impl Streams {
    /// Takes a delta. True when what a session shows changed.
    pub fn delta_from(&mut self, source: &DraftSource, delta: &Delta) -> bool {
        let target = DraftTarget::Item {
            id: &delta.id,
            parent: delta.parent.as_deref(),
        };
        let offset = match delta.update() {
            DeltaUpdate::Full => None,
            DeltaUpdate::Suffix(offset) => Some(offset),
            DeltaUpdate::Unchanged => return false,
            DeltaUpdate::Withdraw => return self.retire_from(source, &delta.thread_id, target),
        };
        let starts_draft = matches!(offset, None | Some(0));
        let sessions = self.0.entry(source.store()).or_default();
        let session = match sessions.entry(delta.thread_id.clone()) {
            Entry::Occupied(entry) => {
                let session = entry.into_mut();
                if &session.source != source {
                    if !starts_draft {
                        return false;
                    }
                    *session = SessionDrafts::new(source);
                }
                session
            }
            Entry::Vacant(entry) if starts_draft => entry.insert(SessionDrafts::new(source)),
            Entry::Vacant(_) => return false,
        };
        let messages = &mut session.messages;
        let at = messages.iter().position(|draft| draft.identity.matches(target));
        match (offset, at) {
            (None, Some(at)) => {
                messages[at] = Draft::from_delta(delta);
                session.prefix_revision = DraftPrefixRevision::next();
            }
            (None | Some(0), None) => {
                messages.push(Draft::from_delta(delta));
                session.prefix_revision = DraftPrefixRevision::next();
            }
            (Some(offset), Some(at)) if messages[at].utf16_len == offset => {
                let draft = &mut messages[at];
                draft.text.push_str(&delta.text);
                draft.utf16_len += utf16_len(&delta.text);
            }
            // It does not follow what is held: wait for the final text.
            (Some(_), Some(at)) => {
                messages.remove(at);
            }
            (Some(_), None) => return false,
        }
        if messages.is_empty() {
            sessions.remove(&delta.thread_id);
        }
        true
    }

    /// Move a verified thread's pending drafts into the cache the windows read.
    pub fn publish_thread(&mut self, source: &DraftSource, thread: &str) -> bool {
        let store = source.store();
        let Some(threads) = self.0.get_mut(&store) else {
            return false;
        };
        let Entry::Occupied(entry) = threads.entry(thread.to_owned()) else {
            return false;
        };
        if entry.get().source != *source {
            return false;
        }
        streams().lock().is_ok_and(|mut streams| {
            let (thread, session) = entry.remove_entry();
            streams.0.entry(store).or_default().insert(thread, session);
            true
        })
    }

    /// Keep a store's published drafts private until each thread's scope is checked again.
    pub fn stage_store(&mut self, store: &DraftStore) -> bool {
        let Some(staged) = streams().lock().ok().and_then(|mut visible| visible.0.remove(store)) else {
            return false;
        };
        let changed = !staged.is_empty();
        self.0.entry(store.clone()).or_default().extend(staged);
        changed
    }

    pub fn thread_sources(&self, store: &DraftStore) -> impl Iterator<Item = (&str, &DraftSource)> {
        self.0
            .get(store)
            .into_iter()
            .flatten()
            .map(|(thread, session)| (thread.as_str(), &session.source))
    }

    pub fn thread_source(&self, store: &DraftStore, thread: &str) -> Option<&DraftSource> {
        self.0.get(store)?.get(thread).map(|session| &session.source)
    }

    pub fn thread_prefix_revision(&self, store: &DraftStore, thread: &str) -> Option<DraftPrefixRevision> {
        self.0.get(store)?.get(thread).map(|session| session.prefix_revision)
    }

    /// Drop a thread's staged drafts if it has received no newer prefix.
    pub fn discard_thread(&mut self, store: &DraftStore, thread: &str, revision: DraftPrefixRevision) {
        if let Some(threads) = self.0.get_mut(store)
            && threads
                .get(thread)
                .is_some_and(|session| session.prefix_revision == revision)
        {
            threads.remove(thread);
        }
    }

    /// Takes a live event. Final text replaces its draft. A turn boundary drops main drafts.
    /// A sub-agent's end drops its own drafts.
    /// True when what the session shows changed.
    pub fn event_from(&mut self, source: &DraftSource, thread: &str, event: &WbEvent) -> bool {
        DraftBoundary::of(event).is_some_and(|boundary| self.retire_from(source, thread, boundary.target))
    }

    /// Retire matching drafts from this producer. True when any drafts were removed.
    pub fn retire_from(&mut self, source: &DraftSource, thread: &str, target: DraftTarget<'_>) -> bool {
        let Some(sessions) = self.0.get_mut(&source.store()) else {
            return false;
        };
        let Some(session) = sessions.get_mut(thread).filter(|session| &session.source == source) else {
            return false;
        };
        let before = session.messages.len();
        session.messages.retain(|draft| !draft.identity.matches(target));
        let changed = session.messages.len() != before;
        if session.messages.is_empty() {
            sessions.remove(thread);
        }
        changed
    }

    /// Drop the drafts this producer can no longer update. True when any drafts were dropped.
    pub fn clear_source(&mut self, source: &DraftSource) -> bool {
        !self.take_source(source).is_empty()
    }

    fn take_source(&mut self, source: &DraftSource) -> Vec<(String, SessionDrafts)> {
        let store = source.store();
        let Some(sessions) = self.0.get_mut(&store) else {
            return Vec::new();
        };
        let threads = sessions.extract_if(|_, session| &session.source == source).collect();
        if sessions.is_empty() {
            self.0.remove(&store);
        }
        threads
    }

    /// Remove drafts whose final text appears in a transcript read from their producer's store.
    fn settle<'a>(&mut self, store: &DraftStore, thread: &str, events: impl IntoIterator<Item = &'a WbEvent>) {
        let Some(sessions) = self.0.get_mut(store) else {
            return;
        };
        let Some(session) = sessions.get_mut(thread) else {
            return;
        };
        for event in events {
            if let Some(target) = DraftBoundary::of(event).and_then(DraftBoundary::after_history_read) {
                session.messages.retain(|draft| !draft.identity.matches(target));
                if session.messages.is_empty() {
                    sessions.remove(thread);
                    break;
                }
            }
        }
    }

    /// What session `thread` is still writing, its messages one after the other; None when nothing streams.
    pub fn text(&self, store: &DraftStore, thread: &str) -> Option<String> {
        self.joined(store, thread, DraftTarget::Lead)
    }

    /// What the sub-agent of call `parent` in session `thread` is still writing; None when nothing streams.
    pub fn agent_text(&self, store: &DraftStore, thread: &str, parent: &str) -> Option<String> {
        self.joined(store, thread, DraftTarget::Child(parent))
    }

    fn joined(&self, store: &DraftStore, thread: &str, target: DraftTarget<'_>) -> Option<String> {
        let messages = &self.0.get(store)?.get(thread)?.messages;
        let text = messages
            .iter()
            .filter(|draft| draft.identity.matches(target))
            .map(|draft| draft.text.as_str())
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        (!text.is_empty()).then_some(text)
    }
}

/// A JavaScript string's length, which `offset` counts in.
fn utf16_len(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

/// Every session's streams, for every window.
pub fn streams() -> &'static Mutex<Streams> {
    static STREAMS: OnceLock<Mutex<Streams>> = OnceLock::new();
    STREAMS.get_or_init(Mutex::default)
}

/// Takes a delta into [`streams`]. True when what a session shows changed.
pub fn delta_from(source: &DraftSource, delta: &Delta) -> bool {
    streams()
        .lock()
        .is_ok_and(|mut streams| streams.delta_from(source, delta))
}

/// Takes a live event into [`streams`]. True when what a session shows changed.
pub fn event_from(source: &DraftSource, thread: &str, event: &WbEvent) -> bool {
    streams()
        .lock()
        .is_ok_and(|mut streams| streams.event_from(source, thread, event))
}

/// Drop a producer's visible drafts. True when any drafts were dropped.
pub fn clear_source(source: &DraftSource) -> bool {
    streams().lock().is_ok_and(|mut streams| streams.clear_source(source))
}

/// Drop this producer's drafts and return their identities by thread.
pub fn clear_source_drafts(source: &DraftSource) -> Vec<(String, Vec<DraftIdentity>)> {
    let Ok(mut streams) = streams().lock() else {
        return Vec::new();
    };
    streams
        .take_source(source)
        .into_iter()
        .map(|(thread, session)| {
            let drafts = session.messages.into_iter().map(|draft| draft.identity).collect();
            (thread, drafts)
        })
        .collect()
}

/// Drop a store's published drafts.
pub fn clear_store(store: &DraftStore) -> bool {
    streams()
        .lock()
        .is_ok_and(|mut streams| streams.0.remove(store).is_some_and(|sessions| !sessions.is_empty()))
}

/// Retire a draft at a boundary from its producer. True when what the session shows changed.
pub fn retire_from(source: &DraftSource, thread: &str, target: DraftTarget<'_>) -> bool {
    streams()
        .lock()
        .is_ok_and(|mut streams| streams.retire_from(source, thread, target))
}

/// Remove drafts whose final text appears in a transcript from the same store.
pub fn settle<'a>(store: &DraftStore, thread: &str, events: impl IntoIterator<Item = &'a WbEvent>) {
    if let Ok(mut streams) = streams().lock() {
        streams.settle(store, thread, events);
    }
}

/// What session `thread` is still writing.
pub fn text(store: &DraftStore, thread: &str) -> Option<String> {
    streams().lock().ok().and_then(|streams| streams.text(store, thread))
}

/// What each of `calls`' sub-agents in session `thread` is still writing, by call; the ones writing nothing left out.
pub fn agent_texts<'a>(
    store: &DraftStore,
    thread: &str,
    calls: impl IntoIterator<Item = &'a str>,
) -> Vec<(String, String)> {
    let Ok(streams) = streams().lock() else {
        return Vec::new();
    };
    calls
        .into_iter()
        .filter_map(|call| {
            streams
                .agent_text(store, thread, call)
                .map(|text| (call.to_string(), text))
        })
        .collect()
}

#[cfg(test)]
#[path = "stream_ownership_tests.rs"]
mod ownership_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LOCAL: DraftStore = DraftStore::Local;

    pub(super) fn delta(id: &str, text: &str, offset: Option<u64>) -> Delta {
        Delta {
            thread_id: "t".into(),
            id: id.into(),
            text: text.into(),
            parent: None,
            offset,
        }
    }

    #[test]
    fn grows_a_message_by_its_suffixes_until_its_final_text() {
        let mut streams = Streams::default();
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m1", "Héllo", None)));
        // "Héllo" is 5 UTF-16 units; the next piece follows them.
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m1", " wörld", Some(5))));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("Héllo wörld"));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m2", "Next", Some(0))));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("Héllo wörld\n\nNext"));
        let landed = serde_json::from_value::<WbEvent>(
            json!({ "kind": "text", "id": "m1", "text": "Héllo wörld", "parent": null }),
        );
        assert!(streams.event_from(&DraftSource::InProcess, "t", &landed.expect("event")));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("Next"));
    }

    #[test]
    fn an_empty_full_delta_withdraws_only_the_exact_draft() {
        let mut streams = Streams::default();
        let source = DraftSource::InProcess;
        let mut child = delta("same", "Child", None);
        child.parent = Some("call".into());
        let mut other_thread = delta("same", "Other session", None);
        other_thread.thread_id = "other".into();
        for draft in [
            delta("same", "Lead", None),
            delta("another", "Second lead", None),
            child,
            other_thread,
        ] {
            assert!(streams.delta_from(&source, &draft));
        }

        assert!(!streams.delta_from(&source, &delta("same", "", Some(4))));
        assert!(!streams.delta_from(&source, &delta("same", "", Some(2))));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("Lead\n\nSecond lead"));

        let withdrawal = delta("same", "", None);
        assert!(streams.delta_from(&source, &withdrawal));
        assert!(!streams.delta_from(&source, &withdrawal));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("Second lead"));
        assert_eq!(streams.agent_text(&LOCAL, "t", "call").as_deref(), Some("Child"));
        assert_eq!(streams.text(&LOCAL, "other").as_deref(), Some("Other session"));
    }

    #[test]
    fn a_piece_that_does_not_fit_waits_for_the_final_text() {
        let mut streams = Streams::default();
        streams.delta_from(&DraftSource::InProcess, &delta("m1", "abc", None));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m1", "xyz", Some(7))));
        assert_eq!(streams.text(&LOCAL, "t"), None);
        // Opened mid-answer: a suffix with nothing held shows nothing.
        assert!(!streams.delta_from(&DraftSource::InProcess, &delta("m2", "tail", Some(12))));
        assert_eq!(streams.text(&LOCAL, "t"), None);
    }

    #[test]
    fn suffix_offsets_count_surrogate_pairs_and_combining_characters() {
        let mut streams = Streams::default();
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "A🦀e\u{301}", None)));
        // A + the surrogate pair + e + the combining accent = five UTF-16 units.
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", " 文🦀", Some(5))));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "!", Some(9))));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("A🦀e\u{301} 文🦀!"));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "invalid", Some(9))));
        assert_eq!(streams.text(&LOCAL, "t"), None);
    }

    #[test]
    fn a_full_replacement_resets_the_suffix_offset() {
        let mut streams = Streams::default();
        streams.delta_from(&DraftSource::InProcess, &delta("m", "a longer draft", None));
        streams.delta_from(&DraftSource::InProcess, &delta("m", "🦀", None));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "!", Some(2))));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("🦀!"));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "stale", Some(14))));
        assert_eq!(streams.text(&LOCAL, "t"), None);
        // A zero-offset suffix can begin a new draft after the mismatched one was dropped.
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "🦀", Some(0))));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m", "?", Some(2))));
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("🦀?"));
    }

    #[test]
    fn a_new_turn_drops_main_drafts_when_the_previous_turn_never_ended_live() {
        let mut streams = Streams::default();
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("m1", "previous answer", None)));
        let mut sub = delta("s1", "still writing", None);
        sub.parent = Some("task_1".into());
        assert!(streams.delta_from(&DraftSource::InProcess, &sub));

        assert!(streams.event_from(
            &DraftSource::InProcess,
            "t",
            &WbEvent::TurnStart {
                turn_id: "turn-2".into(),
            },
        ));

        assert_eq!(streams.text(&LOCAL, "t"), None);
        assert_eq!(
            streams.agent_text(&LOCAL, "t", "task_1").as_deref(),
            Some("still writing")
        );
    }

    #[test]
    fn a_transcript_read_drops_only_drafts_with_matching_final_text() {
        let mut streams = Streams::default();
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("main", "finished main", None)));
        assert!(streams.delta_from(&DraftSource::InProcess, &delta("shared", "unfinished main", None)));
        let mut sub = delta("shared", "finished sub-agent", None);
        sub.parent = Some("task_1".into());
        assert!(streams.delta_from(&DraftSource::InProcess, &sub));
        sub.parent = Some("task_2".into());
        sub.text = "unfinished sub-agent".into();
        assert!(streams.delta_from(&DraftSource::InProcess, &sub));

        streams.settle(
            &LOCAL,
            "t",
            &[
                WbEvent::Text {
                    id: "main".into(),
                    text: "finished main answer".into(),
                    parent: None,
                },
                WbEvent::Text {
                    id: "shared".into(),
                    text: "finished sub-agent answer".into(),
                    parent: Some("task_1".into()),
                },
                WbEvent::TurnEnd {
                    turn_id: "older-turn".into(),
                    status: nexus_workbench::event::TurnStatus::Interrupted,
                    cost_usd: None,
                    duration_ms: 1,
                    error: None,
                    cursor: None,
                },
            ],
        );

        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("unfinished main"));
        assert_eq!(streams.agent_text(&LOCAL, "t", "task_1"), None);
        assert_eq!(
            streams.agent_text(&LOCAL, "t", "task_2").as_deref(),
            Some("unfinished sub-agent")
        );
    }

    #[test]
    fn a_sub_agents_text_and_a_turns_end() {
        let mut streams = Streams::default();
        let mut sub = delta("s1", "inside", None);
        sub.parent = Some("toolu_1".into());
        assert!(streams.delta_from(&DraftSource::InProcess, &sub));
        // It is the sub-agent's, never the main answer.
        assert_eq!(streams.text(&LOCAL, "t"), None);
        assert_eq!(streams.agent_text(&LOCAL, "t", "toolu_1").as_deref(), Some("inside"));
        assert_eq!(streams.agent_text(&LOCAL, "t", "toolu_2"), None);
        streams.delta_from(&DraftSource::InProcess, &delta("m1", "half an answer", None));
        let end = WbEvent::TurnEnd {
            turn_id: "turn-1".into(),
            status: nexus_workbench::event::TurnStatus::Interrupted,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        };
        assert!(streams.event_from(&DraftSource::InProcess, "t", &end));
        assert_eq!(streams.text(&LOCAL, "t"), None);
        // A sub-agent writes on past the turn, until it ends.
        assert_eq!(streams.agent_text(&LOCAL, "t", "toolu_1").as_deref(), Some("inside"));
        sub.parent = Some("toolu_10".into());
        sub.text = "another child".into();
        assert!(streams.delta_from(&DraftSource::InProcess, &sub));
        let task = |status| {
            serde_json::from_value::<WbEvent>(json!({
                "kind": "task", "taskId": "a1", "toolUseId": "toolu_1", "taskType": "local_agent",
                "status": status, "description": ""
            }))
            .expect("task event")
        };
        assert!(!streams.event_from(&DraftSource::InProcess, "t", &task("running")));
        assert!(streams.event_from(&DraftSource::InProcess, "t", &task("completed")));
        assert_eq!(
            streams.agent_text(&LOCAL, "t", "toolu_10").as_deref(),
            Some("another child")
        );
        assert_eq!(streams.agent_text(&LOCAL, "t", "toolu_1"), None);
    }

    /// `subagent.test.ts`'s "the store drops a sub-agent's draft when its final text lands".
    #[test]
    fn drops_a_sub_agents_draft_when_its_final_text_lands() {
        let mut streams = Streams::default();
        streams.delta_from(&DraftSource::InProcess, &delta("m1:0", "Main so far", None));
        let mut sub = delta("s1:0", "Sub so", None);
        sub.parent = Some("task_1".into());
        streams.delta_from(&DraftSource::InProcess, &sub);
        let landed = |id: &str, parent: Option<&str>| -> WbEvent {
            serde_json::from_value(json!({ "kind": "text", "id": id, "text": "done", "parent": parent }))
                .expect("event")
        };
        // The main answer's text with the same id leaves the sub-agent's draft be, and the other way round.
        assert!(!streams.event_from(&DraftSource::InProcess, "t", &landed("s1:0", None)));
        assert!(streams.event_from(&DraftSource::InProcess, "t", &landed("s1:0", Some("task_1"))));
        assert_eq!(streams.agent_text(&LOCAL, "t", "task_1"), None);
        assert_eq!(streams.text(&LOCAL, "t").as_deref(), Some("Main so far"));
        assert!(streams.event_from(&DraftSource::InProcess, "t", &landed("m1:0", None)));
        assert_eq!(streams.text(&LOCAL, "t"), None);
    }
}
