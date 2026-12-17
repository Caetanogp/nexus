//! Source-authorized full partial text, read together with its durable completion boundary.
use crate::draft_boundary::{DraftBoundary, DraftKey, DraftTarget, Snapshot as SnapshotAction};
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
/// When reading or appending events, take the store before the registry and the partial.
/// Publication takes LiveState before the partial. A partial guard never takes another lock.
pub(crate) struct Partial {
    pub(crate) incarnation: String,
    revision: u64,
    first_row: Option<i64>,
    messages: Vec<Message>,
    active: HashSet<DraftKey>,
    finalized: Finalized,
    abandoned_lead: AbandonedLead,
    omitted: HashSet<DraftKey>,
    input: ReplyInput,
}
const MAX_DRAFTS: usize = 4096;

enum Finalized {
    Exact(HashSet<DraftKey>),
    RequireStart(HashSet<DraftKey>),
}

enum AbandonedLead {
    Exact(HashSet<String>),
    Stopped,
}

enum ReplyInput {
    Open,
    LeadStopped,
    RunStopped,
}

impl Default for Partial {
    fn default() -> Self {
        Self {
            incarnation: uuid::Uuid::new_v4().to_string(),
            revision: 0,
            first_row: None,
            messages: vec![],
            active: HashSet::new(),
            finalized: Finalized::Exact(HashSet::new()),
            abandoned_lead: AbandonedLead::Exact(HashSet::new()),
            omitted: HashSet::new(),
            input: ReplyInput::Open,
        }
    }
}
impl Partial {
    fn input_open(&self, id: &str, parent: Option<&str>) -> bool {
        let open = match self.input {
            ReplyInput::Open => true,
            ReplyInput::LeadStopped => parent.is_some(),
            ReplyInput::RunStopped => false,
        };
        open && (parent.is_some()
            || match &self.abandoned_lead {
                AbandonedLead::Exact(ids) => !ids.contains(id),
                AbandonedLead::Stopped => self.active.contains(&(id.to_owned(), None)),
            })
    }

    pub(crate) fn accepts(&self, id: &str, parent: Option<&str>) -> bool {
        let key = (id.to_owned(), parent.map(str::to_owned));
        self.input_open(id, parent)
            && match &self.finalized {
                Finalized::Exact(ids) => {
                    !ids.contains(&key) && (self.active.len() < MAX_DRAFTS || self.active.contains(&key))
                }
                Finalized::RequireStart(_) => self.active.contains(&key),
            }
    }

    pub(super) fn producer_first_row(&self) -> Option<i64> {
        self.first_row
    }

    fn first_row_to_check(&self, id: &str, parent: Option<&str>) -> Option<i64> {
        let key = (id.to_owned(), parent.map(str::to_owned));
        match &self.finalized {
            Finalized::RequireStart(ids)
                if self.input_open(id, parent) && !self.active.contains(&key) && !ids.contains(&key) =>
            {
                self.first_row
            }
            Finalized::Exact(_) | Finalized::RequireStart(_) => None,
        }
    }

    pub(crate) fn started(&mut self, id: String, parent: Option<String>) {
        let open = self.input_open(&id, parent.as_deref());
        let key = (id, parent);
        let retired = match &self.finalized {
            Finalized::Exact(ids) | Finalized::RequireStart(ids) => ids.contains(&key),
        };
        if open && !retired && self.active.len() < MAX_DRAFTS {
            self.active.insert(key);
        }
    }

    pub(crate) fn delta(&mut self, id: &str, parent: Option<&str>, text: &str) -> bool {
        if !self.accepts(id, parent) {
            return false;
        }
        let key = (id.to_owned(), parent.map(str::to_owned));
        if !self.active.contains(&key) && self.active.len() == MAX_DRAFTS {
            return false;
        }
        self.active.insert(key.clone());
        if self.omitted.contains(&key) {
            return true;
        }
        // An oversized partial waits for the durable Text rather than growing a second unbounded copy.
        let other: usize = self
            .messages
            .iter()
            .filter(|m| m.id != id || m.parent.as_deref() != parent)
            .map(|m| m.text.len())
            .sum();
        if other.saturating_add(text.len()) > 1024 * 1024
            || (self.messages.len() >= 64
                && !self
                    .messages
                    .iter()
                    .any(|m| m.id == id && m.parent.as_deref() == parent))
        {
            self.messages.retain(|m| m.id != id || m.parent.as_deref() != parent);
            self.omitted.insert((id.into(), parent.map(str::to_owned)));
            self.revision += 1;
            return true;
        }
        if let Some(message) = self
            .messages
            .iter_mut()
            .find(|m| m.id == id && m.parent.as_deref() == parent)
        {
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
    pub(crate) fn recorded(&mut self, row: &StoredEvent) {
        self.first_row.get_or_insert(row.seq);
        self.event(&row.event);
    }

    pub(crate) fn event(&mut self, event: &WbEvent) {
        if let Some(boundary) = DraftBoundary::of(event) {
            self.settle(&boundary);
        } else {
            self.advance_boundary();
        }
    }

    fn retire(&mut self, target: DraftTarget<'_>) {
        self.messages
            .retain(|message| !target.matches(&message.id, message.parent.as_deref()));
        self.omitted
            .retain(|(id, parent)| !target.matches(id, parent.as_deref()));
        let finalized = &mut self.finalized;
        self.active.retain(|(id, parent)| {
            if !target.matches(id, parent.as_deref()) {
                return true;
            }
            if let Finalized::Exact(ids) = finalized {
                ids.insert((id.clone(), parent.clone()));
            }
            false
        });
        if let Finalized::Exact(finalized) = finalized {
            match target {
                DraftTarget::Item { id, parent } => {
                    finalized.insert((id.to_owned(), parent.map(str::to_owned)));
                }
                DraftTarget::LeadItems(ids) => finalized.extend(ids.iter().cloned().map(|id| (id, None))),
                DraftTarget::Lead | DraftTarget::Child(_) | DraftTarget::All => {}
            }
        }
    }

    fn abandon_lead(&mut self, ids: &[String]) {
        if let AbandonedLead::Exact(abandoned) = &mut self.abandoned_lead {
            for id in ids {
                if abandoned.len() == MAX_DRAFTS && !abandoned.contains(id) {
                    self.abandoned_lead = AbandonedLead::Stopped;
                    break;
                }
                abandoned.insert(id.clone());
            }
        }
    }

    pub(crate) fn settle(&mut self, boundary: &DraftBoundary<'_>) {
        match boundary.snapshot {
            SnapshotAction::Resume => {
                if matches!(self.input, ReplyInput::LeadStopped) {
                    self.input = ReplyInput::Open;
                }
            }
            SnapshotAction::Abandon => {
                if let DraftTarget::LeadItems(ids) = boundary.target {
                    self.abandon_lead(ids);
                }
                self.retire(boundary.target);
            }
            SnapshotAction::PauseLead { until_turn_end } => {
                if until_turn_end {
                    self.input = ReplyInput::LeadStopped;
                }
                self.retire(boundary.target);
            }
            SnapshotAction::Retire => self.retire(boundary.target),
            SnapshotAction::EndLead => {
                self.retire(boundary.target);
                self.abandoned_lead = AbandonedLead::Exact(HashSet::new());
                if matches!(self.input, ReplyInput::LeadStopped) {
                    self.input = ReplyInput::Open;
                }
            }
        }
        self.advance_boundary();
    }

    fn advance_boundary(&mut self) {
        self.enforce_limit();
        self.revision += 1;
    }

    fn enforce_limit(&mut self) {
        if let Finalized::Exact(ids) = &mut self.finalized
            && ids.len() > MAX_DRAFTS
        {
            self.finalized = Finalized::RequireStart(std::mem::take(ids));
        }
    }
    pub(crate) fn stop(&mut self) {
        self.messages.clear();
        self.input = ReplyInput::RunStopped;
        self.revision += 1;
    }
}
impl Workbench {
    pub(crate) fn start_partial(
        &self,
        thread: &str,
        live: &crate::Live,
        id: String,
        parent: Option<String>,
    ) -> Result<()> {
        let mut partial = live.partial.lock().unwrap_or_else(|p| p.into_inner());
        let Some(from) = partial.first_row_to_check(&id, parent.as_deref()) else {
            partial.started(id, parent);
            return Ok(());
        };
        drop(partial);
        // Serialize the history check and the opening with durable completion.
        let store = self.store();
        if !store.has_final_reply(thread, from, &id, parent.as_deref())? {
            live.partial
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .started(id, parent);
        }
        Ok(())
    }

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
    /// Called before throttling/suffix conversion, and only for the exact registered producer.
    #[cfg(test)]
    pub(crate) fn partial_delta(&self, thread: &str, live: &crate::Live, id: &str, parent: Option<&str>, text: &str) {
        let _store = self.store();
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        if lives
            .get(thread)
            .is_some_and(|current| std::ptr::eq(current.as_ref(), live))
        {
            live.partial
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .delta(id, parent, text);
        }
    }
}

#[cfg(test)]
mod tests;
