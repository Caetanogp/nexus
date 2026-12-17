//! Streamed answers (`wb:delta`), as the Nexus app's `workbench/store.ts` (`draft`) keeps them: the text of each message
//! the agent is still writing, by session, until the message's final `text` event lands and the transcript shows it.
//! The workbench sends a delta at most every 50 ms; it is never stored. This build's own runner (`code_run.rs`), the
//! background service and each server (`machines.rs`) hand their deltas and events here, and the open session's view
//! draws the text after its transcript (`workspace/code_view.rs`).
//!
//! A delta with an `offset` carries only what follows that many UTF-16 units of the text sent before. One that does
//! not fit what is held (the session opened mid-answer) drops that message's text: the final event brings it whole.
//! A sub-agent's text (`parent`) streams apart from the main answer, as `subagent.ts` keeps it: its key is prefixed
//! with its call, and it shows inside the sub-agent's open row, never as the main answer.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use nexus_workbench::draft_boundary::{DraftBoundary, DraftTarget};
use nexus_workbench::event::{Delta, DeltaUpdate, WbEvent};

/// The text each session's messages have streamed so far, in the order they began.
#[derive(Debug, Default)]
pub struct Streams(HashMap<String, SessionDrafts>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftSource {
    InProcess,
    BackgroundService,
    Machine(String),
}

#[derive(Debug)]
struct SessionDrafts {
    source: DraftSource,
    messages: Vec<Draft>,
}

#[derive(Debug)]
struct Draft {
    id: String,
    parent: Option<String>,
    text: String,
    /// Offsets count UTF-16 units. Keep the count so each suffix scans only its own text.
    utf16_len: u64,
}

impl Draft {
    fn from_delta(delta: &Delta) -> Self {
        Self {
            id: delta.id.clone(),
            parent: delta.parent.clone(),
            utf16_len: utf16_len(&delta.text),
            text: delta.text.clone(),
        }
    }

    fn matches(&self, target: DraftTarget<'_>) -> bool {
        target.matches(&self.id, self.parent.as_deref())
    }
}

impl Streams {
    /// Takes a delta. True when what a session shows changed.
    pub fn delta(&mut self, delta: &Delta) -> bool {
        self.delta_from(&DraftSource::InProcess, delta)
    }

    pub fn delta_from(&mut self, source: &DraftSource, delta: &Delta) -> bool {
        let offset = match delta.update() {
            DeltaUpdate::Full => None,
            DeltaUpdate::Suffix(offset) => Some(offset),
            DeltaUpdate::Withdraw(boundary) => {
                let Some(session) = self.0.get(&delta.thread_id) else {
                    return false;
                };
                if &session.source != source {
                    return false;
                }
                return self.drop_matching(&delta.thread_id, |draft| draft.matches(boundary.target));
            }
        };
        let session = self.0.entry(delta.thread_id.clone()).or_insert_with(|| SessionDrafts {
            source: source.clone(),
            messages: Vec::new(),
        });
        if &session.source != source {
            if offset.is_some_and(|offset| offset > 0) {
                return false;
            }
            *session = SessionDrafts {
                source: source.clone(),
                messages: Vec::new(),
            };
        }
        let messages = &mut session.messages;
        let at = messages
            .iter()
            .position(|draft| draft.id == delta.id && draft.parent == delta.parent);
        match (offset, at) {
            (None, Some(at)) => messages[at] = Draft::from_delta(delta),
            (None, None) => messages.push(Draft::from_delta(delta)),
            (Some(offset), Some(at)) if messages[at].utf16_len == offset => {
                let draft = &mut messages[at];
                draft.text.push_str(&delta.text);
                draft.utf16_len += utf16_len(&delta.text);
            }
            // It does not follow what is held: wait for the final text.
            (Some(_), Some(at)) => {
                messages.remove(at);
            }
            (Some(0), None) => messages.push(Draft::from_delta(delta)),
            (Some(_), None) => return false,
        }
        if messages.is_empty() {
            self.0.remove(&delta.thread_id);
        }
        true
    }

    /// Takes a live event. Final text replaces its draft. A turn boundary drops main drafts.
    /// A sub-agent's end drops its own drafts.
    /// True when what the session shows changed.
    pub fn event(&mut self, thread: &str, event: &WbEvent) -> bool {
        DraftBoundary::of(event)
            .is_some_and(|boundary| self.drop_matching(thread, |draft| draft.matches(boundary.target)))
    }

    fn retire_from(&mut self, source: &DraftSource, thread: &str, target: DraftTarget<'_>) -> bool {
        self.0.get(thread).is_some_and(|session| &session.source == source)
            && self.drop_matching(thread, |draft| draft.matches(target))
    }

    fn drop_matching(&mut self, thread: &str, matches: impl Fn(&Draft) -> bool) -> bool {
        let Some(session) = self.0.get_mut(thread) else {
            return false;
        };
        let before = session.messages.len();
        session.messages.retain(|draft| !matches(draft));
        let changed = session.messages.len() != before;
        if session.messages.is_empty() {
            self.0.remove(thread);
        }
        changed
    }

    /// A broken connection can miss a withdrawal. Its next catch-up read asks for full current drafts.
    pub fn disconnected(&mut self, source: &DraftSource) {
        self.0.retain(|_, session| &session.source != source);
    }

    /// Remove drafts whose final text appears in a transcript read.
    pub fn settle<'a>(&mut self, thread: &str, events: impl IntoIterator<Item = &'a WbEvent>) {
        let Some(SessionDrafts { messages, .. }) = self.0.get_mut(thread) else {
            return;
        };
        for event in events {
            if let Some(target) = DraftBoundary::of(event).and_then(DraftBoundary::after_history_read) {
                messages.retain(|draft| !draft.matches(target));
                if messages.is_empty() {
                    self.0.remove(thread);
                    break;
                }
            }
        }
    }

    /// What session `thread` is still writing, its messages one after the other; None when nothing streams.
    pub fn text(&self, thread: &str) -> Option<String> {
        self.joined(thread, None)
    }

    /// What the sub-agent of call `parent` in session `thread` is still writing; None when nothing streams.
    pub fn agent_text(&self, thread: &str, parent: &str) -> Option<String> {
        self.joined(thread, Some(parent))
    }

    fn joined(&self, thread: &str, parent: Option<&str>) -> Option<String> {
        let messages = &self.0.get(thread)?.messages;
        let text = messages
            .iter()
            .filter(|draft| draft.parent.as_deref() == parent)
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
pub fn delta(delta: &Delta) -> bool {
    streams().lock().is_ok_and(|mut streams| streams.delta(delta))
}

pub fn delta_from(source: &DraftSource, delta: &Delta) -> bool {
    streams()
        .lock()
        .is_ok_and(|mut streams| streams.delta_from(source, delta))
}

pub fn disconnected(source: &DraftSource) {
    if let Ok(mut streams) = streams().lock() {
        streams.disconnected(source);
    }
}

/// Takes a stored event into [`streams`]. True when what a session shows changed.
pub fn event(thread: &str, event: &WbEvent) -> bool {
    streams().lock().is_ok_and(|mut streams| streams.event(thread, event))
}

/// Apply a live boundary for an event that the transcript received during catch-up.
pub fn retire_from(source: &DraftSource, thread: &str, target: DraftTarget<'_>) -> bool {
    streams()
        .lock()
        .is_ok_and(|mut streams| streams.retire_from(source, thread, target))
}

/// Remove drafts in [`streams`] whose final text appears in a transcript read.
pub fn settle<'a>(thread: &str, events: impl IntoIterator<Item = &'a WbEvent>) {
    if let Ok(mut streams) = streams().lock() {
        streams.settle(thread, events);
    }
}

/// What session `thread` is still writing.
pub fn text(thread: &str) -> Option<String> {
    streams().lock().ok().and_then(|streams| streams.text(thread))
}

/// What each of `calls`' sub-agents in session `thread` is still writing, by call; the ones writing nothing left out.
pub fn agent_texts<'a>(thread: &str, calls: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
    let Ok(streams) = streams().lock() else {
        return Vec::new();
    };
    calls
        .into_iter()
        .filter_map(|call| streams.agent_text(thread, call).map(|text| (call.to_string(), text)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn delta(id: &str, text: &str, offset: Option<u64>) -> Delta {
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
        assert!(streams.delta(&delta("m1", "Héllo", None)));
        // "Héllo" is 5 UTF-16 units; the next piece follows them.
        assert!(streams.delta(&delta("m1", " wörld", Some(5))));
        assert_eq!(streams.text("t").as_deref(), Some("Héllo wörld"));
        assert!(streams.delta(&delta("m2", "Next", Some(0))));
        assert_eq!(streams.text("t").as_deref(), Some("Héllo wörld\n\nNext"));
        let landed = serde_json::from_value::<WbEvent>(
            json!({ "kind": "text", "id": "m1", "text": "Héllo wörld", "parent": null }),
        );
        assert!(streams.event("t", &landed.expect("event")));
        assert_eq!(streams.text("t").as_deref(), Some("Next"));
    }

    #[test]
    fn live_withdrawal_and_reconnect_show_the_same_surviving_drafts() {
        let old = delta("old", "abandoned", None);
        let new = delta("new", "replacement", None);
        let withdraw = delta("old", "", None);
        let mut child = delta("old", "child", None);
        child.parent = Some("call".into());

        for withdrawal_first in [true, false] {
            let mut live = Streams::default();
            let mut reconnected = Streams::default();
            for view in [&mut live, &mut reconnected] {
                view.delta_from(&DraftSource::Machine("server".into()), &old);
                view.delta_from(&DraftSource::Machine("server".into()), &child);
            }
            // Only the continuously connected view receives the withdrawal.
            let pushes = if withdrawal_first {
                [&withdraw, &new]
            } else {
                [&new, &withdraw]
            };
            for push in pushes {
                assert!(live.delta_from(&DraftSource::Machine("server".into()), push));
            }

            reconnected.disconnected(&DraftSource::Machine("server".into()));
            let receipt = WbEvent::Read { seq: 10 };
            reconnected.settle("t", [&receipt]);
            for replay in [&new, &child] {
                reconnected.delta_from(&DraftSource::Machine("server".into()), replay);
            }

            assert!(!live.delta_from(&DraftSource::Machine("server".into()), &withdraw));
            for view in [&live, &reconnected] {
                assert_eq!(view.text("t").as_deref(), Some("replacement"));
                assert_eq!(view.agent_text("t", "call").as_deref(), Some("child"));
            }
        }
    }

    #[test]
    fn reconnect_discards_only_drafts_from_that_connection() {
        let mut streams = Streams::default();
        streams.delta_from(
            &DraftSource::Machine("server".into()),
            &delta("old", "missed withdrawal", None),
        );
        let mut local = delta("local", "local draft", None);
        local.thread_id = "local-session".into();
        streams.delta(&local);

        streams.disconnected(&DraftSource::Machine("server".into()));
        assert_eq!(streams.text("t"), None);
        assert_eq!(streams.text("local-session").as_deref(), Some("local draft"));
        assert!(!streams.delta_from(
            &DraftSource::Machine("server".into()),
            &delta("old", "late tail", Some(17))
        ));
        assert!(streams.delta_from(
            &DraftSource::Machine("server".into()),
            &delta("new", "replayed full text", None)
        ));
        assert_eq!(streams.text("t").as_deref(), Some("replayed full text"));
    }

    #[test]
    fn a_service_disconnect_preserves_in_process_drafts() {
        let mut streams = Streams::default();
        let mut service = delta("service-reply", "background draft", None);
        service.thread_id = "service-session".into();
        streams.delta_from(&DraftSource::BackgroundService, &service);
        streams.delta(&delta("local-reply", "in-process draft", None));

        streams.disconnected(&DraftSource::BackgroundService);
        assert_eq!(streams.text("service-session"), None);
        assert_eq!(streams.text("t").as_deref(), Some("in-process draft"));
    }

    #[test]
    fn an_empty_suffix_keeps_the_draft_until_a_full_withdrawal() {
        let mut streams = Streams::default();
        streams.delta(&delta("item", "draft", None));
        streams.delta(&delta("item", "", Some(5)));
        assert_eq!(streams.text("t").as_deref(), Some("draft"));
        streams.delta(&delta("item", "", None));
        assert_eq!(streams.text("t"), None);
    }

    #[test]
    fn a_piece_that_does_not_fit_waits_for_the_final_text() {
        let mut streams = Streams::default();
        streams.delta(&delta("m1", "abc", None));
        assert!(streams.delta(&delta("m1", "xyz", Some(7))));
        assert_eq!(streams.text("t"), None);
        // Opened mid-answer: a suffix with nothing held shows nothing.
        assert!(!streams.delta(&delta("m2", "tail", Some(12))));
        assert_eq!(streams.text("t"), None);
    }

    #[test]
    fn suffix_offsets_count_surrogate_pairs_and_combining_characters() {
        let mut streams = Streams::default();
        assert!(streams.delta(&delta("m", "A🦀e\u{301}", None)));
        // A + the surrogate pair + e + the combining accent = five UTF-16 units.
        assert!(streams.delta(&delta("m", " 文🦀", Some(5))));
        assert!(streams.delta(&delta("m", "!", Some(9))));
        assert_eq!(streams.text("t").as_deref(), Some("A🦀e\u{301} 文🦀!"));
        assert!(streams.delta(&delta("m", "invalid", Some(9))));
        assert_eq!(streams.text("t"), None);
    }

    #[test]
    fn a_full_replacement_resets_the_suffix_offset() {
        let mut streams = Streams::default();
        streams.delta(&delta("m", "a longer draft", None));
        streams.delta(&delta("m", "🦀", None));
        assert!(streams.delta(&delta("m", "!", Some(2))));
        assert_eq!(streams.text("t").as_deref(), Some("🦀!"));
        assert!(streams.delta(&delta("m", "stale", Some(14))));
        assert_eq!(streams.text("t"), None);
        // A zero-offset suffix can begin a new draft after the mismatched one was dropped.
        assert!(streams.delta(&delta("m", "🦀", Some(0))));
        assert!(streams.delta(&delta("m", "?", Some(2))));
        assert_eq!(streams.text("t").as_deref(), Some("🦀?"));
    }

    #[test]
    fn a_new_turn_drops_main_drafts_when_the_previous_turn_never_ended_live() {
        let mut streams = Streams::default();
        assert!(streams.delta(&delta("m1", "previous answer", None)));
        let mut sub = delta("s1", "still writing", None);
        sub.parent = Some("task_1".into());
        assert!(streams.delta(&sub));

        assert!(streams.event(
            "t",
            &WbEvent::TurnStart {
                turn_id: "turn-2".into(),
            },
        ));

        assert_eq!(streams.text("t"), None);
        assert_eq!(streams.agent_text("t", "task_1").as_deref(), Some("still writing"));
    }

    #[test]
    fn a_transcript_read_drops_only_drafts_with_matching_final_text() {
        let mut streams = Streams::default();
        assert!(streams.delta(&delta("main", "finished main", None)));
        assert!(streams.delta(&delta("shared", "unfinished main", None)));
        let mut sub = delta("shared", "finished sub-agent", None);
        sub.parent = Some("task_1".into());
        assert!(streams.delta(&sub));
        sub.parent = Some("task_2".into());
        sub.text = "unfinished sub-agent".into();
        assert!(streams.delta(&sub));

        streams.settle(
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

        assert_eq!(streams.text("t").as_deref(), Some("unfinished main"));
        assert_eq!(streams.agent_text("t", "task_1"), None);
        assert_eq!(
            streams.agent_text("t", "task_2").as_deref(),
            Some("unfinished sub-agent")
        );
    }

    #[test]
    fn a_sub_agents_text_and_a_turns_end() {
        let mut streams = Streams::default();
        let mut sub = delta("s1", "inside", None);
        sub.parent = Some("toolu_1".into());
        assert!(streams.delta(&sub));
        // It is the sub-agent's, never the main answer.
        assert_eq!(streams.text("t"), None);
        assert_eq!(streams.agent_text("t", "toolu_1").as_deref(), Some("inside"));
        assert_eq!(streams.agent_text("t", "toolu_2"), None);
        streams.delta(&delta("m1", "half an answer", None));
        let end = WbEvent::TurnEnd {
            turn_id: "turn-1".into(),
            status: nexus_workbench::event::TurnStatus::Interrupted,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        };
        assert!(streams.event("t", &end));
        assert_eq!(streams.text("t"), None);
        // A sub-agent writes on past the turn, until it ends.
        assert_eq!(streams.agent_text("t", "toolu_1").as_deref(), Some("inside"));
        let ended = serde_json::from_value::<WbEvent>(json!({
            "kind": "task", "taskId": "a1", "toolUseId": "toolu_1", "taskType": "local_agent", "agentType": null,
            "status": "completed", "description": "", "toolCount": null, "totalTokens": null, "durationMs": null
        }));
        assert!(streams.event("t", &ended.expect("event")));
        assert_eq!(streams.agent_text("t", "toolu_1"), None);
    }

    /// `subagent.test.ts`'s "the store drops a sub-agent's draft when its final text lands".
    #[test]
    fn drops_a_sub_agents_draft_when_its_final_text_lands() {
        let mut streams = Streams::default();
        streams.delta(&delta("m1:0", "Main so far", None));
        let mut sub = delta("s1:0", "Sub so", None);
        sub.parent = Some("task_1".into());
        streams.delta(&sub);
        let landed = |id: &str, parent: Option<&str>| -> WbEvent {
            serde_json::from_value(json!({ "kind": "text", "id": id, "text": "done", "parent": parent }))
                .expect("event")
        };
        // The main answer's text with the same id leaves the sub-agent's draft be, and the other way round.
        assert!(!streams.event("t", &landed("s1:0", None)));
        assert!(streams.event("t", &landed("s1:0", Some("task_1"))));
        assert_eq!(streams.agent_text("t", "task_1"), None);
        assert_eq!(streams.text("t").as_deref(), Some("Main so far"));
        assert!(streams.event("t", &landed("m1:0", None)));
        assert_eq!(streams.text("t"), None);
    }
}
