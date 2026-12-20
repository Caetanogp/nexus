//! Link sessions (LINK.md, Reliability): a phone's link outlives a dropped WebSocket.
//!
//! When the phone's `auth` offers the `resume` feature, every message but `auth`, `hello`, `ping`, `pong`, `ack` and
//! `bye` carries a number `n`, 1, 2, 3… per direction. Each side acks what it processed (`{"type":"ack","n"}`) after
//! 32 messages, 250 ms after the first unacked one, and before a graceful close, and keeps what it sent until it is
//! acked: at most 1024 messages or 8 MiB, past which the session no longer resumes. After a drop the computer keeps the
//! session 120 s, at most 4 per phone, for the same phone to resume with `auth.resume`; `hello` then says `resumed` and
//! both sides replay what the other has not processed. A duplicate is dropped; a gap closes the link (4000) for a
//! resume. A phone without the feature gets a link with no numbers, which ends with its WebSocket.
//!
//! [`Core`] is the numbering, with no I/O. [`Sessions`] runs each session in a task between the app (its [`App`]) and
//! whichever link carries it now.
//!
//! Nothing the app sends is dropped: [`Outbox::send`] waits while the session's queue is full, the session takes from
//! the queue only while a link carries it, and each message waits for room on that link. A session waiting for a resume
//! holds its senders until the phone is back or the session ends, so its buffer holds only what a link took.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::channel::{Accepted, Link, Out};
use crate::message::{Bye, Hello, Message, RESUME};

/// How long a dropped session waits for its phone to resume it.
pub const KEEP: Duration = Duration::from_secs(120);
/// The most sessions one phone keeps; a new one evicts the oldest.
pub const PER_PHONE: usize = 4;
/// The most unacked messages a side keeps for a replay.
pub const BUFFER_MESSAGES: usize = 1024;
/// The most bytes of unacked messages a side keeps for a replay.
pub const BUFFER_BYTES: usize = 8 * 1024 * 1024;
/// An ack goes out once this many numbered messages are unacked…
pub const ACK_EVERY: u64 = 32;
/// …or this long after the first of them arrived.
pub const ACK_AFTER: Duration = Duration::from_millis(250);

/// What a received document is, once numbered.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// A new message for the app.
    Deliver(Message),
    /// An `ack`: the buffer dropped what it names.
    Acked,
    /// A `bye`: the peer closes this link on purpose.
    Bye(String),
    /// Processed before (a replay): dropped.
    Duplicate,
    /// A number was skipped: a protocol error.
    Gap,
    /// A known type whose fields do not fit.
    Invalid,
    /// An unknown type, or nothing to act on.
    Ignore,
}

/// One session's numbering both ways, with no I/O.
#[derive(Debug)]
pub struct Core {
    /// Both sides offer `resume`: messages are numbered, acked and kept.
    resume: bool,
    /// The last number sent.
    sent: u64,
    /// The highest number processed from the peer.
    processed: u64,
    /// What was sent and not acked: number, document, size.
    buffer: VecDeque<(u64, Value, usize)>,
    bytes: usize,
    resumable: bool,
    /// Numbered messages processed since the last ack this side sent.
    unacked: u64,
}

impl Core {
    pub fn new(resume: bool) -> Core {
        Core {
            resume,
            sent: 0,
            processed: 0,
            buffer: VecDeque::new(),
            bytes: 0,
            resumable: resume,
            unacked: 0,
        }
    }

    pub fn resume(&self) -> bool {
        self.resume
    }

    /// Whether a drop can still be resumed: the buffer kept everything unacked.
    pub fn resumable(&self) -> bool {
        self.resumable
    }

    /// The highest number processed from the peer: `hello.n` and every `ack`.
    pub fn processed(&self) -> u64 {
        self.processed
    }

    /// `message` as it goes out: numbered and kept, when the session is numbered.
    pub fn number(&mut self, message: &Message) -> Value {
        let mut doc = serde_json::to_value(message).unwrap_or(Value::Null);
        if !self.resume || !message.numbered() {
            return doc;
        }
        self.sent += 1;
        if let Some(object) = doc.as_object_mut() {
            object.insert("n".into(), Value::from(self.sent));
        }
        if self.resumable {
            let size = serde_json::to_vec(&doc).map(|json| json.len()).unwrap_or(0);
            self.buffer.push_back((self.sent, doc.clone(), size));
            self.bytes += size;
            if self.buffer.len() > BUFFER_MESSAGES || self.bytes > BUFFER_BYTES {
                // Keep running; the next reconnect just won't resume.
                self.resumable = false;
                self.buffer.clear();
                self.bytes = 0;
            }
        }
        doc
    }

    /// Reads one received document.
    pub fn receive(&mut self, doc: Value) -> Incoming {
        let n = doc.get("n").and_then(Value::as_u64);
        let message = match serde_json::from_value::<Message>(doc) {
            Ok(message) => Ok(message),
            Err(_) => Err(()),
        };
        match &message {
            Ok(Message::Ack { n }) => {
                self.acked(*n);
                return Incoming::Acked;
            }
            Ok(Message::Bye { reason }) => return Incoming::Bye(reason.clone()),
            Ok(Message::Unknown) => {}
            Ok(message) if !message.numbered() => return Incoming::Ignore,
            _ => {}
        }
        if self.resume {
            let Some(n) = n else {
                // A numbered session's message must say its number; an unknown type may not.
                return if matches!(message, Ok(Message::Unknown)) {
                    Incoming::Ignore
                } else {
                    Incoming::Gap
                };
            };
            if n <= self.processed {
                return Incoming::Duplicate;
            }
            if n > self.processed + 1 {
                return Incoming::Gap;
            }
            self.processed = n;
            self.unacked += 1;
        }
        match message {
            Ok(Message::Unknown) => Incoming::Ignore,
            Ok(message) => Incoming::Deliver(message),
            Err(()) => Incoming::Invalid,
        }
    }

    /// Whether an ack is due now by count.
    pub fn ack_due(&self) -> bool {
        self.resume && self.unacked >= ACK_EVERY
    }

    /// Whether some processed message is not acked yet.
    pub fn owes_ack(&self) -> bool {
        self.resume && self.unacked > 0
    }

    /// The ack to send now, if one is owed.
    pub fn ack(&mut self) -> Option<Value> {
        if !self.owes_ack() {
            return None;
        }
        self.unacked = 0;
        serde_json::to_value(Message::Ack { n: self.processed }).ok()
    }

    /// The peer processed everything up to `n`: it leaves the buffer.
    pub fn acked(&mut self, n: u64) {
        while self.buffer.front().is_some_and(|(number, _, _)| *number <= n) {
            if let Some((_, _, size)) = self.buffer.pop_front() {
                self.bytes -= size;
            }
        }
    }

    /// What to re-send to a peer that processed up to `n`: None when the buffer no longer holds all of it.
    pub fn replay_after(&self, n: u64) -> Option<Vec<Value>> {
        if !self.resumable || n > self.sent {
            return None;
        }
        if n < self.sent && self.buffer.front().is_none_or(|(first, _, _)| *first > n + 1) {
            return None;
        }
        Some(
            self.buffer
                .iter()
                .filter(|(number, _, _)| *number > n)
                .map(|(_, doc, _)| doc.clone())
                .collect(),
        )
    }
}

/// A new session id: 16 random bytes, base64url.
fn session_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The app's way to send to the phone, whichever link carries the session now.
#[derive(Clone)]
pub struct Outbox {
    messages: mpsc::Sender<Message>,
    /// Apart from the messages, so a close is never stuck behind a full queue.
    closes: mpsc::UnboundedSender<Bye>,
}

impl Outbox {
    /// Sends `message`, waiting while the session's queue is full or no link carries it. False once the session ended.
    pub async fn send(&self, message: Message) -> bool {
        self.messages.send(message).await.is_ok()
    }

    /// Ends the session on purpose: an ack if one is owed, `bye{reason}`, then the close code.
    pub fn close(&self, reason: Bye) {
        let _ = self.closes.send(reason);
    }
}

/// A new session for the app: its id, its phone, what the phone sends, and the way back.
pub struct App {
    pub session: String,
    pub device: String,
    pub inbox: mpsc::Receiver<Message>,
    pub outbox: Outbox,
}

enum Attach {
    /// A link that resumed the session after the phone processed up to `n`.
    Resumed { link: Link, hello: Box<Hello>, n: u64 },
    /// A newer session from the same phone evicts this one.
    Evict,
}

struct Slot {
    device: String,
    created: Instant,
    core: Mutex<Core>,
    attach: mpsc::UnboundedSender<Attach>,
    /// When its link dropped; None while a link carries it.
    detached: Mutex<Option<Instant>>,
}

/// Every link session this computer keeps.
#[derive(Default)]
pub struct Sessions {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}

impl Sessions {
    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Slot>>> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many sessions are kept now, linked or waiting for a resume.
    pub fn len(&self) -> usize {
        self.slots().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Runs a verified link. `hello` is the computer's, without the session fields: they are filled here. A link that
    /// resumes a kept session joins it and returns None; the app's session goes on. Otherwise a new session starts and
    /// its [`App`] is returned.
    pub fn attach(self: &Arc<Self>, accepted: Accepted, hello: Hello) -> Option<App> {
        let Accepted { device, auth, link } = accepted;
        let resume = auth.features.iter().any(|feature| feature == RESUME);
        if resume && let Some(asked) = &auth.resume {
            let slot = self.slots().get(&asked.session).cloned();
            if let Some(slot) = slot
                && slot.device == device
                && slot
                    .detached
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_none_or(|at| at.elapsed() < KEEP)
                && slot
                    .core
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .replay_after(asked.n)
                    .is_some()
            {
                let attach = Attach::Resumed {
                    link,
                    hello: Box::new(hello),
                    n: asked.n,
                };
                match slot.attach.send(attach) {
                    Ok(()) => return None,
                    // The session ended meanwhile: a new one starts with the link.
                    Err(mpsc::error::SendError(Attach::Resumed { link, hello, .. })) => {
                        return Some(self.start(device, resume, link, *hello));
                    }
                    Err(_) => return None,
                }
            }
        }
        Some(self.start(device, resume, link, hello))
    }

    fn start(self: &Arc<Self>, device: String, resume: bool, link: Link, hello: Hello) -> App {
        // At most PER_PHONE sessions per phone: the oldest go.
        {
            let slots = self.slots();
            let mut mine: Vec<&Arc<Slot>> = slots.values().filter(|slot| slot.device == device).collect();
            mine.sort_by_key(|slot| slot.created);
            let over = (mine.len() + 1).saturating_sub(PER_PHONE);
            for slot in mine.into_iter().take(over) {
                let _ = slot.attach.send(Attach::Evict);
            }
        }
        let id = session_id();
        let (attach, attaches) = mpsc::unbounded_channel();
        let slot = Arc::new(Slot {
            device: device.clone(),
            created: Instant::now(),
            core: Mutex::new(Core::new(resume)),
            attach,
            detached: Mutex::new(None),
        });
        self.slots().insert(id.clone(), slot.clone());
        let (messages, message_rx) = mpsc::channel(256);
        let (closes, close_rx) = mpsc::unbounded_channel();
        let (inbound, inbox) = mpsc::channel(256);
        let driver = Driver {
            sessions: self.clone(),
            id: id.clone(),
            slot,
            link: None,
            inbound,
            first_unacked: None,
        };
        nexus_task::spawn(driver.run(link, hello, attaches, message_rx, close_rx));
        App {
            session: id,
            device,
            inbox,
            outbox: Outbox { messages, closes },
        }
    }

    fn forget(&self, id: &str) {
        self.slots().remove(id);
    }
}

/// One session's task: the app on one side, whichever link carries the session on the other.
struct Driver {
    sessions: Arc<Sessions>,
    id: String,
    slot: Arc<Slot>,
    link: Option<Link>,
    inbound: mpsc::Sender<Message>,
    first_unacked: Option<Instant>,
}

/// How a session's loop ended.
enum End {
    /// The app ended it, or it was not resumable when its link dropped, or its 120 s ran out.
    Done,
}

impl Driver {
    fn core(&self) -> std::sync::MutexGuard<'_, Core> {
        self.slot.core.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn set_detached(&self, at: Option<Instant>) {
        *self.slot.detached.lock().unwrap_or_else(|p| p.into_inner()) = at;
    }

    fn hello(&self, mut hello: Hello, resumed: bool) -> Value {
        let core = self.core();
        if core.resume() {
            hello.features = vec![RESUME.into()];
            hello.session = Some(self.id.clone());
            hello.resumed = Some(resumed);
            hello.n = resumed.then(|| core.processed());
        }
        serde_json::to_value(Message::Hello(hello)).unwrap_or(Value::Null)
    }

    /// Sends one document on the link; a link that does not take it is dropped.
    async fn put(&mut self, doc: Value) {
        if let Some(link) = &self.link
            && link.outbox.send(Out::Doc(doc)).await.is_err()
        {
            self.detach();
        }
    }

    fn detach(&mut self) {
        if self.link.take().is_some() {
            self.set_detached(Some(Instant::now()));
        }
        self.first_unacked = None;
    }

    /// Closes the current link with `reason`: an owed ack, `bye`, then the close code.
    async fn close_link(&mut self, reason: Bye) {
        let Some(link) = self.link.take() else { return };
        let ack = self.core().ack();
        if let Some(ack) = ack {
            let _ = link.outbox.send(Out::Doc(ack)).await;
        }
        link.close(reason).await;
    }

    async fn run(
        mut self,
        first: Link,
        hello: Hello,
        mut attaches: mpsc::UnboundedReceiver<Attach>,
        mut messages: mpsc::Receiver<Message>,
        mut closes: mpsc::UnboundedReceiver<Bye>,
    ) {
        let doc = self.hello(hello, false);
        self.link = Some(first);
        self.put(doc).await;
        let End::Done = self.serve(&mut attaches, &mut messages, &mut closes).await;
        self.sessions.forget(&self.id);
    }

    async fn serve(
        &mut self,
        attaches: &mut mpsc::UnboundedReceiver<Attach>,
        messages: &mut mpsc::Receiver<Message>,
        closes: &mut mpsc::UnboundedReceiver<Bye>,
    ) -> End {
        let mut app_gone = false;
        loop {
            // A session whose link dropped waits for a resume, but only while it can resume.
            let detached = *self.slot.detached.lock().unwrap_or_else(|p| p.into_inner());
            if self.link.is_none() {
                let resumable = self.core().resumable();
                if !resumable || detached.is_none_or(|at| at.elapsed() >= KEEP) {
                    return End::Done;
                }
            }
            let expiry = detached.map_or_else(|| Instant::now() + KEEP, |at| at + KEEP);
            let ack_at = self.first_unacked.map(|at| at + ACK_AFTER);
            tokio::select! {
                close = closes.recv(), if !app_gone => match close {
                    Some(reason) => {
                        self.close_link(reason).await;
                        return End::Done;
                    }
                    // The app is gone: what it queued still goes out, then the session ends (below).
                    None => app_gone = true,
                },
                // Only while a link carries the session: a sender waits through a drop instead of filling the buffer.
                message = messages.recv(), if self.link.is_some() => match message {
                    None => {
                        self.close_link(Bye::ShuttingDown).await;
                        return End::Done;
                    }
                    Some(message) => {
                        let doc = self.core().number(&message);
                        self.put(doc).await;
                    }
                },
                doc = async {
                    match &mut self.link {
                        Some(link) => link.inbox.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    let Some(doc) = doc else {
                        self.detach();
                        continue;
                    };
                    let incoming = self.core().receive(doc);
                    match incoming {
                        Incoming::Deliver(message) => {
                            if self.inbound.send(message).await.is_err() {
                                self.close_link(Bye::ShuttingDown).await;
                                return End::Done;
                            }
                            self.after_processed().await;
                        }
                        Incoming::Invalid => {
                            let error = Message::error(None, "invalid_message", Some("The message could not be read."));
                            let doc = self.core().number(&error);
                            self.put(doc).await;
                            self.after_processed().await;
                        }
                        Incoming::Gap => {
                            // A protocol error: the phone resumes on a new link.
                            self.close_link(Bye::Protocol).await;
                            self.set_detached(Some(Instant::now()));
                        }
                        // The phone closes this link on purpose; the session waits for a resume.
                        Incoming::Bye(_) => self.detach(),
                        Incoming::Acked | Incoming::Duplicate | Incoming::Ignore => {}
                    }
                }
                attach = attaches.recv() => match attach {
                    None | Some(Attach::Evict) => {
                        self.close_link(Bye::Replaced).await;
                        return End::Done;
                    }
                    Some(Attach::Resumed { link, hello, n }) => {
                        // The phone came back on a newer link: the old one, if it still stands, goes.
                        self.close_link(Bye::Replaced).await;
                        let (hello, replay) = {
                            let doc = self.hello(*hello, true);
                            let mut core = self.core();
                            let replay = core.replay_after(n).unwrap_or_default();
                            core.acked(n);
                            (doc, replay)
                        };
                        self.link = Some(link);
                        self.set_detached(None);
                        self.put(hello).await;
                        for doc in replay {
                            self.put(doc).await;
                        }
                    }
                },
                () = async {
                    match ack_at {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => {
                    self.send_ack().await;
                }
                () = tokio::time::sleep_until(expiry), if self.link.is_none() => {}
            }
        }
    }

    /// After a numbered message was processed: an ack at 32, or a timer for one 250 ms after the first.
    async fn after_processed(&mut self) {
        let (due, owed) = {
            let core = self.core();
            (core.ack_due(), core.owes_ack())
        };
        if due {
            self.send_ack().await;
        } else if owed && self.first_unacked.is_none() {
            self.first_unacked = Some(Instant::now());
        }
    }

    async fn send_ack(&mut self) {
        self.first_unacked = None;
        let ack = self.core().ack();
        if let Some(ack) = ack {
            self.put(ack).await;
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
