//! Source-authorized full partial text, read together with its durable completion boundary.
use crate::draft_boundary::{DraftBoundary, DraftKey, DraftTarget, ReplyStop, Snapshot as SnapshotAction};
use crate::event::{StoredEvent, ThreadSummary, WbEvent};
use crate::{Result, Workbench};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub parent: Option<String>,
    pub text: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub thread_id: String,
    pub summary: ThreadSummary,
    pub incarnation: Option<String>,
    pub revision: u64,
    pub through_seq: i64,
    pub events: Vec<StoredEvent>,
    pub more: bool,
    pub messages: Vec<Message>,
}
/// Snapshot reads and durable writes take store, registry, then partial.
/// Publication holds LiveState and releases the registry before taking partial.
/// Withdrawal takes LiveState, then partial. A partial guard never takes another lock.
/// Reading the durable log does not clear logical draft text.
pub(crate) struct Partial {
    pub(crate) incarnation: String,
    revision: u64,
    messages: Vec<Message>,
    finalized: HashSet<DraftKey>,
    /// A lead stop blocks lead deltas until a turn boundary. A run stop blocks all further deltas.
    stopped: Option<ReplyStop>,
    overflow: bool,
}
impl Default for Partial {
    fn default() -> Self {
        Self {
            incarnation: uuid::Uuid::new_v4().to_string(),
            revision: 0,
            messages: vec![],
            finalized: HashSet::new(),
            stopped: None,
            overflow: false,
        }
    }
}
impl Partial {
    fn allows_reply(&self, parent: Option<&str>) -> bool {
        match self.stopped {
            None => true,
            Some(ReplyStop::Lead) => parent.is_some(),
            Some(ReplyStop::Run) => false,
        }
    }

    /// Return whether publication can still accept input from this reply.
    pub(crate) fn delta(&mut self, id: &str, parent: Option<&str>, text: &str) -> bool {
        if !self.allows_reply(parent) {
            return false;
        }
        if self.overflow || self.finalized.contains(&(id.into(), parent.map(str::to_string))) {
            return true;
        }
        let item = DraftTarget::Item { id, parent };
        let matches = |message: &Message| item.matches(&message.id, message.parent.as_deref());
        // An oversized partial waits for the durable Text rather than growing a second unbounded copy.
        let other: usize = self
            .messages
            .iter()
            .filter(|message| !matches(message))
            .map(|m| m.text.len())
            .sum();
        if other.saturating_add(text.len()) > 1024 * 1024
            || (self.messages.len() >= 64 && !self.messages.iter().any(matches))
        {
            self.messages.retain(|message| !matches(message));
            self.finalized.insert((id.into(), parent.map(str::to_string)));
            if self.finalized.len() > 4096 {
                self.finalized.clear();
                self.messages.clear();
                self.overflow = true;
            }
            self.revision += 1;
            return true;
        }
        if let Some(message) = self.messages.iter_mut().find(|message| matches(message)) {
            message.text = text.into();
        } else {
            self.messages.push(Message {
                id: id.into(),
                parent: parent.map(str::to_string),
                text: text.into(),
            });
        }
        self.revision += 1;
        true
    }
    pub(crate) fn event(&mut self, event: &WbEvent) {
        if let Some(boundary) = DraftBoundary::of(event) {
            self.settle(&boundary);
        } else if !self.overflow {
            self.revision += 1;
        }
    }

    pub(crate) fn settle(&mut self, boundary: &DraftBoundary<'_>) {
        let advance_revision = !self.overflow || matches!(boundary.snapshot, SnapshotAction::Stop(_));
        match boundary.snapshot {
            SnapshotAction::Resume => self.resume_lead(),
            SnapshotAction::Retire => self.retire(boundary.target),
            SnapshotAction::EndLead => {
                self.resume_lead();
                self.retire(boundary.target);
            }
            SnapshotAction::Stop(stop) => {
                if self.stopped.is_none() || matches!(stop, ReplyStop::Run) {
                    self.stopped = Some(stop);
                }
                self.messages
                    .retain(|message| !boundary.target.matches(&message.id, message.parent.as_deref()));
            }
        }

        if self.finalized.len() > 4096 {
            self.finalized.clear();
            self.messages.clear();
            self.overflow = true;
        }

        if advance_revision {
            self.revision += 1;
        }
    }

    fn resume_lead(&mut self) {
        if matches!(self.stopped, Some(ReplyStop::Lead)) {
            self.stopped = None;
        }
    }

    fn retire(&mut self, target: DraftTarget<'_>) {
        if self.overflow {
            return;
        }
        self.messages.retain(|message| {
            if target.matches(&message.id, message.parent.as_deref()) {
                self.finalized.insert((message.id.clone(), message.parent.clone()));
                false
            } else {
                true
            }
        });
        // A final message also blocks late deltas when its draft never arrived.
        match target {
            DraftTarget::Item { id, parent } => {
                self.finalized.insert((id.to_owned(), parent.map(str::to_owned)));
            }
            DraftTarget::Lead | DraftTarget::Child(_) | DraftTarget::All => {}
        }
    }

    pub(crate) fn withdraw(&mut self, target: DraftTarget<'_>) {
        let before = self.messages.len();
        self.messages
            .retain(|message| !target.matches(&message.id, message.parent.as_deref()));
        if self.messages.len() != before {
            self.revision += 1;
        }
    }
}
impl Workbench {
    /// A coherent durable/partial cut. No launch/account identity is serialized.
    pub fn thread_stream(&self, thread_id: &str, after_seq: i64) -> Result<Snapshot> {
        if after_seq < 0 {
            return Err("Invalid stream event cursor.".into());
        }
        let store = self.store();
        let record = store.thread(thread_id)?.ok_or("No such session.")?;
        let account_free = crate::session_scope::SessionScope::decode(&record.scope).is_local()
            && self.inner.host.shows_account_free_sessions();
        let identity = if account_free {
            None
        } else {
            Some(
                self.inner
                    .host
                    .session_choice_identity()
                    .ok_or("Sign in to read live text.")?,
            )
        };
        if !self.emits_scope(&record.scope) {
            return Err("That session is not in this organization.".into());
        }
        // Retain the registry lock across the cut: old process A cannot be substituted for new B.
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        let live = lives.get(thread_id);
        if live.is_some_and(|live| live.scope != record.scope || (!account_free && live.identity != identity)) {
            return Err("The running session belongs to another sign-in.".into());
        }
        let mut events = store.stream_events_after(thread_id, after_seq)?;
        let more = events.len() > 256;
        events.truncate(256);
        let through_seq = store.last_event_seq(thread_id)?;
        if after_seq > through_seq {
            return Err("The stream event cursor is ahead of this store.".into());
        }
        let (incarnation, revision, messages) = if let Some(live) = live {
            let partial = live.partial.lock().unwrap_or_else(|p| p.into_inner());
            (
                Some(partial.incarnation.clone()),
                partial.revision,
                if more { vec![] } else { partial.messages.clone() },
            )
        } else {
            (None, 0, vec![])
        };
        if !self.emits_scope(&record.scope) || (!account_free && self.inner.host.session_choice_identity() != identity)
        {
            return Err("The session's sign-in changed during the read.".into());
        }
        Ok(Snapshot {
            thread_id: thread_id.into(),
            summary: record.summary,
            incarnation,
            revision,
            through_seq,
            events,
            more,
            messages,
        })
    }
}

#[cfg(test)]
mod tests;
