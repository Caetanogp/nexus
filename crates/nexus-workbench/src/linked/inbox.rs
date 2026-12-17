//! A session's inbox: the messages other sessions send it, kept apart from the person's queue (`LiveState::turns`).
//!
//! A message waits in the `inbox` table (`store/inbox.rs`) as `pending` until its recipient is idle. Then the pump
//! takes up to [`BATCH`] of them, frames them ([`frame`]), and sends them as one automatic turn. The person's queued
//! messages go first: a run with any turn or queued message is not idle. The pump runs on a send, at a turn's end,
//! when a paused queue empties, at startup, and when a halt clears. It never delivers to a halted, stopping, starting
//! or archived session.
//!
//! One rule keeps it exactly once: a message becomes `delivered` in the same transaction that logs the `User` row
//! carrying it (`WbEvent::User::inbox_ids`). Every change is logged in the recipient's log as it is made
//! (`WbEvent::InboxSent`, `InboxEdited`, `InboxState`), so its transcript shows each message and how far it got.
//! If the run stops before it sends the carrier to the agent, the messages return to `pending`.
//!
//! An item's ids ([`InboxId`]) are the table's own: no person queue control, which takes an event's seq, can reach it.

mod as_session;
pub mod frame;
mod lifecycle;
mod nudge;
pub mod pull;
mod steer_claim;

use serde::Serialize;

use super::{Halt, OrchCode, OrchError, refuse};
use crate::app_actions::setup_rights::{self, Authority, Evidence};
use crate::event::{InboxRelation, InboxStatus, Sender, SessionAgent, StoredEvent, ThreadStatus, WbEvent};
use crate::store::{InboxNote, InboxRow, NewInbox, ThreadRecord};
use crate::{SendContext, Workbench, now_ms};

/// How long a message waits before it expires: 24 hours.
pub const TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// The most messages that may wait from one session to another.
pub const MAX_PER_SENDER: usize = 20;
/// The most messages that may wait for one session.
pub const MAX_PER_TARGET: usize = 100;
/// The most messages one delivery carries.
pub const BATCH: usize = 10;

/// `start`'s answer when the run is at work: the message stays in the inbox.
pub(crate) const BUSY: &str = "That session is at work: the message waits in its inbox.";
pub(crate) const QUIT: &str = "Nexus is shutting down.";
/// `begin_turn`'s refusal of another session's message that would wait in the person's queue.
pub(crate) const NOT_QUEUED: &str = "Another session's message waits in its inbox, not in the person's queue.";
/// Rolls back the exact carrier unless a run takes responsibility for it.
pub(crate) struct InboxAdmission<'a> {
    workbench: &'a Workbench,
    thread_id: &'a str,
    seq: Option<i64>,
}

impl<'a> InboxAdmission<'a> {
    pub(crate) fn begin(workbench: &'a Workbench, thread_id: &'a str) -> crate::Result<Self> {
        if workbench.shutting_down() {
            return Err(QUIT.into());
        }
        Ok(Self {
            workbench,
            thread_id,
            seq: None,
        })
    }

    pub(crate) fn log(&mut self, user: WbEvent) -> crate::Result<StoredEvent> {
        self.workbench
            .log_inbox_delivery(self.thread_id, user, |seq| self.track(seq))
    }

    pub(crate) fn track(&mut self, seq: i64) -> crate::Result<()> {
        let admitted = self.workbench.inner.inbox_admissions.send_if_modified(|carriers| {
            if self.workbench.shutting_down() {
                return false;
            }
            *carriers.entry((self.thread_id.to_string(), seq)).or_default() += 1;
            true
        });
        if !admitted {
            return Err(QUIT.into());
        }
        self.seq = Some(seq);
        Ok(())
    }

    pub(crate) fn keep(&mut self) {
        if let Some(seq) = self.seq.take() {
            self.workbench.inner.inbox_admissions.send_if_modified(|carriers| {
                let key = (self.thread_id.to_string(), seq);
                let Some(count) = carriers.get_mut(&key) else {
                    return false;
                };
                *count -= 1;
                if *count == 0 {
                    carriers.remove(&key);
                }
                true
            });
        }
    }
}

impl Drop for InboxAdmission<'_> {
    fn drop(&mut self) {
        if let Some(seq) = self.seq
            && let Err(error) = self.workbench.restore_inbox_prompt(self.thread_id, seq)
        {
            eprintln!("nexus-workbench: {}: {error}", self.thread_id);
        }
        self.keep();
    }
}

/// The refusal of a side chat as a message's target. A side chat (`side_chat.rs`) is a fork with its own log, and the
/// inbox addresses sessions.
pub(crate) const SIDE_CHAT_TARGET: &str =
    "That is a side chat, not a session: it has no inbox. Message the session it was opened from.";
/// The delivery found a message of its batch no longer waiting: the pump reads the inbox again.
const STALE: &str = "An inbox message changed while it was being delivered.";

/// An inbox message's id: the `inbox` table's row id, the `message_id` its sender holds. Never an event's seq.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct InboxId(pub i64);

/// A message the inbox took: its id, and whether the pump delivered it at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Accepted {
    pub id: InboxId,
    pub delivered: bool,
    pub interrupted: bool,
}

/// How the inbox holds a message it takes: whether it counted an automatic turn, and the sender's key, if any.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Taken<'a> {
    pub counted: bool,
    pub key: Option<&'a str>,
    pub next_turn_only: bool,
    pub setup_authority: Option<&'a Authority>,
}

impl Taken<'_> {
    /// A notice from Nexus: no turn, no key.
    pub(crate) const NOTICE: Taken<'static> = Taken {
        counted: false,
        key: None,
        next_turn_only: false,
        setup_authority: None,
    };
}

/// Who `sender` is to `target`.
pub(crate) fn relation(sender: &ThreadRecord, target: &ThreadRecord) -> InboxRelation {
    if target.summary.parent_thread_id.as_deref() == Some(sender.summary.id.as_str()) {
        InboxRelation::Parent
    } else if sender.summary.parent_thread_id.as_deref() == Some(target.summary.id.as_str()) {
        InboxRelation::Child
    } else {
        InboxRelation::Peer
    }
}

impl Workbench {
    /// Puts `text` from `sender` in `target`'s inbox, then runs its pump. The caller holds `target`'s message gate
    /// and has counted the automatic turn in `roots`: given back when the inbox refuses it.
    ///
    /// Refused: the inbox holds [`MAX_PER_SENDER`] of the sender's messages, or [`MAX_PER_TARGET`] in all
    /// (`inbox_full`).
    pub(super) async fn inbox_send(
        &self,
        sender: &ThreadRecord,
        target: &ThreadRecord,
        text: &str,
        roots: &[String],
        key: Option<&str>,
    ) -> Result<Accepted, OrchError> {
        if target.summary.side_chat {
            for root in roots {
                self.give_back_turn(root);
            }
            return refuse(OrchCode::BadInput, SIDE_CHAT_TARGET);
        }
        let accepted = self.inbox_accept(
            &sender.summary.id,
            &sender.summary.title,
            &target.summary.id,
            relation(sender, target),
            text,
            Taken {
                counted: true,
                key,
                next_turn_only: false,
                setup_authority: None,
            },
        );
        let id = match accepted {
            Ok(id) => id,
            Err(error) => {
                for root in roots {
                    self.give_back_turn(root);
                }
                return Err(error);
            }
        };
        Ok(self.inbox_finish_send(sender, target, id, false).await)
    }

    pub(super) async fn inbox_finish_send(
        &self,
        sender: &ThreadRecord,
        target: &ThreadRecord,
        id: InboxId,
        interrupted: bool,
    ) -> Accepted {
        let delivered = match self.pump_inbox_locked(&target.summary.id).await {
            Ok(ids) => ids.contains(&id.0),
            Err(error) => {
                eprintln!("nexus-workbench: {}: {error}", target.summary.id);
                false
            }
        };
        if !delivered && !interrupted {
            let from = Sender::Session {
                thread_id: sender.summary.id.clone(),
                title: sender.summary.title.clone(),
            };
            self.nudge_inbox(&target.summary.id, &from);
        }
        Accepted {
            id,
            delivered,
            interrupted,
        }
    }

    /// A retry: the message `sender_id` already sent `target_id` with `key`, as it stands now. None without a key, or
    /// for a key not used within the time to live ([`TTL_MS`]). The caller asks under the target's message gate, so two sends with one key can't both
    /// miss it.
    pub(crate) fn inbox_repeat(
        &self,
        sender_id: &str,
        target_id: &str,
        key: Option<&str>,
    ) -> Result<Option<InboxRow>, OrchError> {
        match key {
            Some(key) => Ok(self.reader().inbox_keyed(sender_id, target_id, key, now_ms())?),
            None => Ok(None),
        }
    }

    /// Saves a pending message and logs it in the recipient's log, in one transaction. A notice (`counted` false) is
    /// never refused for the limits: its sender is Nexus.
    pub(crate) fn inbox_accept(
        &self,
        sender_id: &str,
        sender_title: &str,
        target_id: &str,
        relation: InboxRelation,
        text: &str,
        Taken {
            counted,
            key,
            next_turn_only,
            setup_authority,
        }: Taken<'_>,
    ) -> Result<InboxId, OrchError> {
        let at = now_ms();
        let from = Sender::Session {
            thread_id: sender_id.into(),
            title: sender_title.into(),
        };
        // `Acp` has no id on the wire: an event that names it would not save.
        let agent = self
            .reader()
            .thread(sender_id)
            .ok()
            .flatten()
            .map(|sender| sender.summary.agent)
            .filter(|agent| *agent != SessionAgent::Acp);
        let taken = self.append_atomic_with(
            |store| {
                if relation != InboxRelation::Notice {
                    let (mine, all) = store.inbox_pending_counts(sender_id, target_id)?;
                    if mine >= MAX_PER_SENDER || all >= MAX_PER_TARGET {
                        return Ok((None, Vec::new()));
                    }
                }
                let id = store.inbox_insert(&NewInbox {
                    thread_id: target_id,
                    sender_id,
                    sender_title,
                    relation,
                    body: text,
                    idem_key: key,
                    created_at: at,
                    expires_at: at + TTL_MS,
                    counted,
                    next_turn_only,
                })?;
                let sent = store.append(
                    target_id,
                    at,
                    &WbEvent::InboxSent {
                        inbox_id: id,
                        from,
                        relation,
                        text: text.into(),
                        at,
                        agent,
                    },
                )?;
                Ok((Some(InboxId(id)), vec![sent]))
            },
            |id| {
                if let (Some(id), Some(authority)) = (id, setup_authority) {
                    self.setup_provenance()
                        .remember(Evidence::Inbox(id.0), authority.clone());
                }
            },
        )?;
        taken.ok_or_else(|| {
            OrchError::new(
                OrchCode::InboxFull,
                format!(
                    "Too many messages wait for that session: at most {MAX_PER_SENDER} from this session and \
                     {MAX_PER_TARGET} in all. Wait for it to take them, or cancel one with edit_message."
                ),
            )
        })
    }

    /// Runs the session's pump in the background, when a message waits for it.
    pub(crate) fn poke_inbox(&self, thread_id: &str) {
        if !self.reader().inbox_waiting(thread_id).unwrap_or(false) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (this, id) = (self.clone(), thread_id.to_string());
        runtime.spawn(async move {
            if let Err(error) = this.pump_inbox(&id).await {
                eprintln!("nexus-workbench: {id}: {error}");
            }
        });
    }

    /// The session's notes of `kind` (`store::inbox_notes`), oldest first. For tests and diagnostics: no transcript
    /// shows them.
    pub fn inbox_notes(&self, thread_id: &str, kind: crate::store::InboxKind) -> crate::Result<Vec<InboxNote>> {
        Ok(self
            .reader()
            .notes(thread_id, kind)?
            .into_iter()
            .map(InboxNote::from)
            .collect())
    }

    /// At startup: messages whose time ran out expire, and every session with a message or a subscribed result
    /// waiting gets it. A result batch still on its way when the app closed is no longer on its way.
    pub(crate) fn poke_all_inboxes(&self) {
        if let Err(error) = self.recover_inbox_steers() {
            eprintln!("nexus-workbench: inbox steers: {error}");
        }
        self.expire_inbox();
        match self.reader().inbox_recipients() {
            Ok(ids) => ids.iter().for_each(|id| self.poke_inbox(id)),
            Err(error) => eprintln!("nexus-workbench: inbox: {error}"),
        }
        self.resume_peer_results();
        self.settle_all_result_notes();
    }

    /// The pump, under the session's message gate. The ids it delivered.
    pub(crate) async fn pump_inbox(&self, thread_id: &str) -> crate::Result<Vec<i64>> {
        let gate = self.creation_gate(&super::halts::message_gate(thread_id));
        let _gate = gate.lock().await;
        self.pump_inbox_locked(thread_id).await
    }

    /// The pump, for a caller that holds the session's message gate: it delivers the oldest waiting messages as one
    /// turn when the session is idle. A delivery that fails leaves them pending.
    pub(crate) async fn pump_inbox_locked(&self, thread_id: &str) -> crate::Result<Vec<i64>> {
        self.expire_inbox();
        // A message cancelled while its batch was framed: read the inbox again, a few times at most.
        for _ in 0..3 {
            if !self.inbox_open(thread_id)? {
                return Ok(Vec::new());
            }
            let mut batch = self.store().inbox_pending(thread_id, BATCH)?;
            // One sender per turn: its `User` row names that sender, and a parent's message resets the watch budget
            // (`send_logged`'s `from_parent`). The first row (a reservation first) picks it; the rest wait a turn.
            if let Some(sender) = batch.first().map(|row| row.sender_id.clone()) {
                batch.retain(|row| row.sender_id == sender);
            }
            batch.sort_unstable_by_key(|row| row.id);
            let Some(first) = batch.first() else {
                return Ok(Vec::new());
            };
            let ids: Vec<i64> = batch.iter().map(|row| row.id).collect();
            let from = Sender::Session {
                thread_id: first.sender_id.clone(),
                title: first.sender_title.clone(),
            };
            let context = SendContext {
                inbox_ids: ids.clone(),
                setup_authority: self.inbox_setup_authority(&batch),
                ..Default::default()
            };
            match self
                .send_logged(thread_id, &self.frame_of(&batch), vec![], Some(from), false, context)
                .await
            {
                Ok(_) => {
                    // Keep setup provenance for a prompt that has to return to the inbox after a failed launch.
                    // One turn carried the batch: the turns its other messages counted go back.
                    for row in batch.iter().skip(1) {
                        self.inbox_refund(row);
                    }
                    return Ok(ids);
                }
                Err(error) if error == STALE => continue,
                Err(error) => {
                    if matches!(error.as_str(), BUSY | QUIT) || super::halts::is_refusal(&error) {
                        return Ok(Vec::new());
                    }
                    return Err(error);
                }
            }
        }
        Ok(Vec::new())
    }

    /// Whether the session may take its inbox now: not halted, archived, stopping or starting, and idle.
    fn inbox_open(&self, thread_id: &str) -> crate::Result<bool> {
        if self.shutting_down() {
            return Ok(false);
        }
        let Some(record) = self.reader().thread(thread_id)? else {
            return Ok(false);
        };
        if record.summary.archived || Halt::of(&record).is_some() {
            return Ok(false);
        }
        Ok(match self.live(thread_id) {
            Some(live) => {
                let state = live.state();
                state.idle() && !state.settling_turn && !state.steered_notices.holds()
            }
            None => record.summary.status != ThreadStatus::Starting,
        })
    }

    /// The frame for `batch`, with each sender's agent as its session says now.
    pub(crate) fn inbox_setup_authority(&self, batch: &[InboxRow]) -> Option<Authority> {
        let provenance = self.setup_provenance();
        setup_rights::shared(batch.iter().map(|row| provenance.authority(&Evidence::Inbox(row.id))))
    }

    fn frame_of(&self, batch: &[InboxRow]) -> String {
        let agents: Vec<Option<&'static str>> = batch
            .iter()
            .map(|row| {
                let sender = self.reader().thread(&row.sender_id).ok().flatten();
                sender.map(|record| crate::driver::label(record.summary.agent))
            })
            .collect();
        let items: Vec<frame::Item<'_>> = batch
            .iter()
            .zip(&agents)
            .map(|(row, agent)| frame::Item {
                id: row.id,
                from: &row.sender_id,
                title: &row.sender_title,
                agent: *agent,
                relation: row.relation,
                body: &row.body,
            })
            .collect();
        frame::frame(&items)
    }

    /// `send_logged`'s write of a `User` row that carries inbox messages: the row, each message's change to
    /// `delivered` and its `InboxState`, in one transaction. Refused, writing nothing, when one no longer waits.
    fn log_inbox_delivery(
        &self,
        thread_id: &str,
        user: WbEvent,
        track: impl FnOnce(i64) -> crate::Result<()>,
    ) -> crate::Result<StoredEvent> {
        let ids = match &user {
            WbEvent::User { inbox_ids, .. } => inbox_ids.clone(),
            _ => Vec::new(),
        };
        self.append_atomic(|store| {
            let at = now_ms();
            let row = store.append(thread_id, at, &user)?;
            let mut events = vec![row.clone()];
            for id in ids {
                if !store.inbox_set_state(id, InboxStatus::Pending, InboxStatus::Delivered, None, Some(row.seq))? {
                    return Err(STALE.into());
                }
                events.push(store.append(
                    thread_id,
                    at,
                    &WbEvent::InboxState {
                        inbox_id: id,
                        state: InboxStatus::Delivered,
                        reason: None,
                        delivered_seq: Some(row.seq),
                    },
                )?);
            }
            // The registry lock in append_atomic orders this registration with shutdown.
            track(row.seq)?;
            Ok((row, events))
        })
    }

    /// Restores an inbox batch whose turn ended before it could send its opening prompt.
    pub(crate) fn restore_inbox_prompt(&self, thread_id: &str, seq: i64) -> crate::Result<()> {
        self.append_atomic(|store| {
            let at = now_ms();
            let mut events = Vec::new();
            for row in store.inbox_delivered_by(thread_id, seq)? {
                let id = row.id;
                if row.thread_id != thread_id
                    || row.state != InboxStatus::Delivered
                    || !store.inbox_set_state(id, InboxStatus::Delivered, InboxStatus::Pending, None, None)?
                {
                    continue;
                }
                events.push(store.append(
                    thread_id,
                    at,
                    &WbEvent::InboxState {
                        inbox_id: id,
                        state: InboxStatus::Pending,
                        reason: None,
                        delivered_seq: None,
                    },
                )?);
            }
            if !events.is_empty() {
                events.push(store.append(thread_id, at, &WbEvent::QueueCancel { seq })?);
            }
            Ok(((), events))
        })
    }

    /// The sessions whose trees message `row` counted its automatic turn in: its recipient's and its sender's.
    fn inbox_roots(&self, row: &InboxRow) -> Vec<String> {
        let mut roots: Vec<String> = Vec::new();
        for id in [&row.thread_id, &row.sender_id] {
            if let Ok(Some(record)) = self.reader().thread(id)
                && let Ok(root) = self.root_of(&record)
                && !roots.contains(&root)
            {
                roots.push(root);
            }
        }
        roots
    }

    /// Gives back the automatic turn message `row` counted, once.
    fn inbox_refund(&self, row: &InboxRow) {
        if !row.counted {
            return;
        }
        match self.store().inbox_uncount(row.id) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                eprintln!("nexus-workbench: inbox: {error}");
                return;
            }
        }
        for root in self.inbox_roots(row) {
            self.give_back_turn(&root);
        }
    }
}
