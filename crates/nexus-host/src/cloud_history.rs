//! A cloud machine's session history, sent to Gateway, so the apps read a session while the
//! machine sleeps. The workbench's log stays the source: this task reads it and sends what Gateway does not have yet.
//!
//! - It starts from Gateway's list of the machine's threads and their last numbers, at boot and after a wake, and
//!   after any answer that says the two disagree. It then sends each thread's events after that number, in order.
//! - Threads take turns, one batch each, so a long backlog does not hold the others back. A failure about one thread
//!   makes only that thread wait ([`lanes`]). A failure that says Gateway is out of reach makes the whole task wait.
//! - An append is idempotent, so a batch sent twice (a lost answer, a restart) stores nothing twice. A retry sends
//!   each event with the redaction of its first try ([`pins`]), so the same number always sends the same bytes.
//! - An event over Gateway's per-event cap goes with its images drawn smaller (`shrink`), so screenshots reach the
//!   apps. Only when that is not enough does it go as its size alone.
//! - It never blocks a session: it reads the store on its own connection, and a failed call only waits and retries,
//!   from 2 seconds up to 5 minutes.
//! - Gateway keeps an archived thread's history, so the apps still read it. The task finishes the history of an
//!   archived thread that Gateway keeps, and starts none for one it does not: those events may hold secrets that this
//!   host no longer knows.
//! - Only a thread deleted on the machine has its history deleted on Gateway. A thread of an agent that this host does
//!   not know is still in the log: its history stays, and the task sends none of its events. A stored event that differs from the
//!   machine's (`event_conflict`) never deletes the history: the task reads Gateway's numbers again and goes on.
//! - When the organization turns `cloudHistory` off, Gateway stores nothing: the task asks again every 10 minutes.
//!
//! The contract is the "Session history" routes of `/v1/cloud/machines/{id}`, with the machine's own token.

mod lanes;
mod pins;
mod shrink;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_client::Error;
use nexus_workbench::store::{EventText, LoggedThread, Reader};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::Result;
use crate::agent_files::AgentFiles;
use crate::cloud::CloudFile;
use crate::files::Credentials;
use crate::secrets::{HistorySecrets, Redactor};

/// How often a machine with nothing to send looks at its log again.
pub const TICK: Duration = Duration::from_secs(3);
/// The first wait after a failed call; it doubles up to [`MOST_BACKOFF`].
const FIRST_BACKOFF: Duration = Duration::from_secs(2);
const MOST_BACKOFF: Duration = Duration::from_secs(5 * 60);
/// How long the task waits while the organization's `cloudHistory` is off, or Gateway refuses the machine.
const RECHECK: Duration = Duration::from_secs(10 * 60);
/// How long it waits once the person's stored history is at Gateway's cap.
const FULL: Duration = Duration::from_secs(60 * 60);

/// Events in one call (Gateway takes 64).
const BATCH_EVENTS: usize = 32;
/// A batch's bodies as JSON text, under Gateway's 1 MB request limit with room for the rest.
const BATCH_BYTES: usize = 640 * 1024;
/// Gateway keeps a body up to this many bytes. A larger one is sent with smaller images ([`shrink`]), else as its size
/// only, as Gateway would store it.
const MAX_EVENT_BYTES: usize = 256 * 1024;

// What the task logs. Fixed texts: none carries a session's content.
const OFF: &str = "nexus-host: cloud session history is off for this organization. Nothing is sent.";
const RETRYING: &str = "nexus-host: cloud session history could not reach Nexus Gateway. It retries.";
const REFUSED: &str = "nexus-host: Nexus Gateway refused this machine's session history. It asks again later.";
const AT_CAP: &str = "nexus-host: this person's cloud session history is full. Sending waits.";
const LOCAL: &str = "nexus-host: cloud session history could not read the session log. It retries.";
const NO_KEY: &str = "nexus-host: a cloud machine without its Nexus key; no session history is sent.";

/// How often the host looks for `cloud.json` before it starts: the cloud provider may write it after the host started.
const LOOK: Duration = Duration::from_secs(2);

/// Starts once `cloud.json` is there, with the machine's own token, then runs until the host stops.
pub(crate) async fn begin(
    log: Reader,
    cloud: PathBuf,
    credentials: PathBuf,
    home: PathBuf,
    files: Arc<AgentFiles>,
    secrets: HistorySecrets,
) {
    let file = loop {
        if let Some(file) = CloudFile::load(&cloud) {
            break file;
        }
        tokio::time::sleep(LOOK).await;
    };
    let Some(saved) = Credentials::load(&credentials) else {
        eprintln!("{NO_KEY}");
        return;
    };
    secrets.remember([saved.token.as_str()]);
    secrets.remember_process_env();
    secrets
        .remember_gh_token(crate::provision::github_token_command(&home))
        .await;
    let gateway = file
        .gateway_url
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| saved.gateway.clone());
    // A wake rewrites the credentials file with a fresh token: each call reads it, so history follows the wake.
    let client = crate::gateway::TokenClient::new(&gateway, Some(saved.token))
        .following(credentials)
        .remembering(secrets.clone());
    run(
        log,
        Gateway {
            client,
            machine_id: file.machine_id,
        },
        files,
        secrets,
    )
    .await;
}

/// Gateway's side, as the task uses it.
pub trait Remote: Send + Sync {
    /// The machine's threads with stored history: their last numbers. None: history is off.
    fn marks(&self) -> BoxFuture<'_, std::result::Result<Option<HashMap<String, i64>>, Error>>;
    /// Appends a batch. The thread's last stored number; None: history is off.
    fn append<'a>(
        &'a self,
        thread_id: &'a str,
        events: Vec<Value>,
    ) -> BoxFuture<'a, std::result::Result<Option<i64>, Error>>;
    fn delete<'a>(&'a self, thread_id: &'a str) -> BoxFuture<'a, std::result::Result<(), Error>>;
    /// Reads the credentials file again, so a fresh token joins the redaction set before this round's batch is
    /// built ([`crate::gateway::TokenClient`]). A remote that follows no file does nothing.
    fn refresh(&self) {}
    /// Whether the credentials file holds another token than the one this remote last used. A remote that follows no
    /// file answers false, so a refusal waits the whole recheck.
    fn token_changed(&self) -> bool {
        false
    }
}

/// The machine's log, as the task reads it.
pub trait Log: Send + Sync {
    fn threads(&self) -> Result<Vec<LoggedThread>>;
    fn events_after(&self, thread_id: &str, after: i64, limit: usize) -> Result<Vec<EventText>>;
}

impl Log for Reader {
    fn threads(&self) -> Result<Vec<LoggedThread>> {
        self.logged_threads()
    }

    fn events_after(&self, thread_id: &str, after: i64, limit: usize) -> Result<Vec<EventText>> {
        self.event_texts_after(thread_id, after, limit)
    }
}

/// Gateway, with the machine's own token, read again for each call ([`crate::gateway::TokenClient`]).
pub(crate) struct Gateway {
    pub(crate) client: crate::gateway::TokenClient,
    pub(crate) machine_id: String,
}

impl Remote for Gateway {
    fn marks(&self) -> BoxFuture<'_, std::result::Result<Option<HashMap<String, i64>>, Error>> {
        Box::pin(async move {
            let client = self.client.client();
            // Inline, so scripts/api-requirement.mjs reads the operation.
            let list = client
                .get(&format!("/v1/cloud/machines/{}/history", self.machine_id))
                .await?;
            Ok(marks_of(&list))
        })
    }

    fn append<'a>(
        &'a self,
        thread_id: &'a str,
        events: Vec<Value>,
    ) -> BoxFuture<'a, std::result::Result<Option<i64>, Error>> {
        Box::pin(async move {
            let client = self.client.client();
            let answer = client
                .post(
                    &format!("/v1/cloud/machines/{}/history/{}/events", self.machine_id, thread_id),
                    json!({ "events": events }),
                )
                .await?;
            Ok(appended_of(&answer))
        })
    }

    fn delete<'a>(&'a self, thread_id: &'a str) -> BoxFuture<'a, std::result::Result<(), Error>> {
        Box::pin(async move {
            let client = self.client.client();
            client
                .delete(&format!("/v1/cloud/machines/{}/history/{}", self.machine_id, thread_id))
                .await?;
            Ok(())
        })
    }

    fn refresh(&self) {
        self.client.client();
    }

    fn token_changed(&self) -> bool {
        self.client.token_changed()
    }
}

/// `GET …/history`'s marks; None when history is off.
fn marks_of(list: &Value) -> Option<HashMap<String, i64>> {
    if list["enabled"] == Value::Bool(false) {
        return None;
    }
    let threads = list["threads"].as_array().map(Vec::as_slice).unwrap_or_default();
    Some(
        threads
            .iter()
            .filter_map(|thread| Some((thread["threadId"].as_str()?.to_string(), thread["lastSeq"].as_i64()?)))
            .collect(),
    )
}

/// `POST …/events`' last stored number; None when history is off.
fn appended_of(answer: &Value) -> Option<i64> {
    if answer["enabled"] == Value::Bool(false) {
        return None;
    }
    Some(answer["lastSeq"].as_i64().unwrap_or(0))
}

/// One event as Gateway takes it: its stored text, else that text with smaller images ([`shrink`]), else only its
/// size when Gateway would not keep the text.
fn wire(event: &EventText, redactor: &Redactor) -> (Value, usize) {
    let bytes = event.body.len();
    let body = redactor.body(&event.body).and_then(|body| {
        if body.len() <= MAX_EVENT_BYTES {
            return Some(body);
        }
        let fitted = shrink::fit(&body, MAX_EVENT_BYTES)?;
        let fitted = redactor.body(&fitted)?.into_owned();
        (fitted.len() <= MAX_EVENT_BYTES).then_some(Cow::Owned(fitted))
    });
    let value = match body {
        Some(body) => json!({ "seq": event.seq, "at": event.at, "body": body }),
        None => json!({ "seq": event.seq, "at": event.at, "omittedBytes": bytes }),
    };
    let size = value.to_string().len();
    if size > BATCH_BYTES {
        // Escaping made it too large for one call: its size only, the same on every try.
        let only = json!({ "seq": event.seq, "at": event.at, "omittedBytes": bytes });
        let size = only.to_string().len();
        return (only, size);
    }
    (value, size)
}

/// The events of one call: in order, at least one, at most [`BATCH_BYTES`] of JSON. Each event is redacted with
/// `redactor(seq)`.
fn batch<'a>(events: &[EventText], redactor: impl Fn(i64) -> &'a Redactor) -> Vec<Value> {
    let mut out = Vec::new();
    let mut total = 0;
    for event in events {
        let (value, size) = wire(event, redactor(event.seq));
        if !out.is_empty() && total + size > BATCH_BYTES {
            break;
        }
        total += size;
        out.push(value);
    }
    out
}

/// What a round ended with, and how long the task waits before the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Gateway has every thread's log, except threads that wait after their own failure.
    Done,
    /// The organization's `cloudHistory` is off.
    Off,
    /// The marks were wrong (a thread deleted on Gateway, say): read them again now.
    Resync,
    /// A call failed; wait and retry.
    Failed,
    /// Gateway refused the machine (its token, or the machine is gone).
    Refused,
    /// The person's history is at Gateway's cap.
    Full,
    /// The log could not be read.
    Local,
}

/// The task's state: Gateway's last number per thread, once read.
pub struct Pusher<L, R> {
    log: L,
    remote: R,
    secrets: HistorySecrets,
    agent_files: Option<Arc<AgentFiles>>,
    marks: Option<HashMap<String, i64>>,
    /// Each thread's wait after a call about it failed.
    lanes: lanes::Lanes,
    /// The redaction of each event sent and not yet acknowledged.
    pins: pins::Pins,
    /// An answer said Gateway's numbers differ from the marks: read them again when the round ends.
    stale: bool,
}

/// What one batch of one thread ended with.
enum Step {
    /// Gateway has the batch, and the thread has more.
    More,
    /// Gateway has the thread's whole log.
    Done,
    /// Gateway's number for the thread differs from its mark: the thread waits for the marks to be read again.
    Stale,
    /// A call about this thread alone failed: the thread waits on its own.
    Thread(Error),
    /// The task cannot go on with any thread: the round ends.
    Stop(Outcome),
}

/// Whom a failed call is about.
enum Scope {
    /// Gateway refused or could not take any call from this machine.
    Machine(Outcome),
    /// Gateway refused the call for the thread it named.
    Thread,
}

impl<L: Log, R: Remote> Pusher<L, R> {
    #[cfg(test)]
    fn new(log: L, remote: R) -> Self {
        Self::with_secrets(log, remote, HistorySecrets::default())
    }

    fn with_secrets(log: L, remote: R, secrets: HistorySecrets) -> Self {
        Pusher {
            log,
            remote,
            secrets,
            agent_files: None,
            marks: None,
            lanes: lanes::Lanes::default(),
            pins: pins::Pins::default(),
            stale: false,
        }
    }

    /// Sends what Gateway lacks, and deletes what the machine no longer keeps.
    pub async fn round(&mut self) -> Outcome {
        // A wake's fresh token joins the redaction set before this round's events are written.
        self.remote.refresh();
        if self.marks.is_none() {
            match self.remote.marks().await {
                Ok(Some(marks)) => self.marks = Some(marks),
                Ok(None) => return Outcome::Off,
                Err(error) => return failed(&error),
            }
        }
        let Ok(threads) = self.log.threads() else {
            return Outcome::Local;
        };
        if let Some(outcome) = self.delete_gone(&threads).await {
            return self.end(outcome);
        }
        let now = Instant::now();
        let mut due: Vec<&LoggedThread> = threads
            .iter()
            .filter(|thread| self.wants(thread) && self.lanes.due(&thread.id, now))
            .collect();
        // One batch for each thread in turn, until none has more.
        while !due.is_empty() {
            let mut more = Vec::new();
            for thread in due {
                match self.step(thread).await {
                    Step::More => more.push(thread),
                    Step::Done | Step::Stale => {}
                    Step::Thread(error) => self.wait_alone(&thread.id, &error),
                    Step::Stop(outcome) => return self.end(outcome),
                }
            }
            due = more;
        }
        self.end(Outcome::Done)
    }

    /// The round's outcome. When an answer said the marks are wrong, the next round reads them again first.
    fn end(&mut self, outcome: Outcome) -> Outcome {
        if !std::mem::take(&mut self.stale) {
            return outcome;
        }
        self.marks = None;
        match outcome {
            Outcome::Done => Outcome::Resync,
            other => other,
        }
    }

    /// Deletes the history of each thread that the machine's log no longer holds. An archived thread, and one whose
    /// agent this build does not know, is still in the log, so its history stays. Some when the round must end.
    async fn delete_gone(&mut self, threads: &[LoggedThread]) -> Option<Outcome> {
        let logged: HashSet<&str> = threads.iter().map(|thread| thread.id.as_str()).collect();
        let now = Instant::now();
        let gone: Vec<String> = self
            .marks
            .iter()
            .flat_map(|marks| marks.keys())
            .filter(|id| !logged.contains(id.as_str()) && self.lanes.due(id, now))
            .cloned()
            .collect();
        for id in gone {
            match self.remote.delete(&id).await {
                Ok(()) => self.forget(&id),
                Err(error) => match scope(&error) {
                    Scope::Machine(outcome) => return Some(outcome),
                    Scope::Thread => self.wait_alone(&id, &error),
                },
            }
        }
        None
    }

    /// Whether the thread has events that Gateway lacks and that the task sends. An archived thread only finishes a
    /// history that Gateway keeps. This build does not read the events of a thread whose agent it does not know.
    fn wants(&self, thread: &LoggedThread) -> bool {
        if !thread.known {
            return false;
        }
        match self.marks.as_ref().and_then(|marks| marks.get(&thread.id)) {
            Some(mark) => *mark < thread.last_seq,
            None => !thread.archived,
        }
    }

    /// Sends one batch of the thread's events after Gateway's last number.
    async fn step(&mut self, thread: &LoggedThread) -> Step {
        let mark = self.mark(&thread.id);
        if mark >= thread.last_seq {
            return Step::Done;
        }
        self.pins.acknowledged(&thread.id, mark);
        let Ok(events) = self.log.events_after(&thread.id, mark, BATCH_EVENTS) else {
            return Step::Stop(Outcome::Local);
        };
        if events.is_empty() {
            return Step::Done;
        }
        // Drawing screenshots smaller takes a moment of CPU: off the runtime's threads.
        let secrets = self.secrets.clone();
        let files = self.agent_files.clone();
        let pinned = self.pins.of(&thread.id);
        let Ok((sent, through, current)) = tokio::task::spawn_blocking(move || {
            // A provision or edit can replace the files before the next agent launch reads them.
            if let Some(files) = files {
                files.learn_history_secrets();
            }
            let current = secrets.snapshot();
            let sent = batch(&events, |seq| pins::choose(&pinned, &current, seq));
            let through = events[sent.len() - 1].seq;
            (sent, through, current)
        })
        .await
        else {
            return Step::Stop(Outcome::Local);
        };
        // Before the call: its answer may be lost after Gateway stored the batch.
        self.pins.sent(&thread.id, through, current);
        match self.remote.append(&thread.id, sent).await {
            // Gateway's number did not move past the mark: the two disagree.
            Ok(Some(last)) if last <= mark => {
                self.stale = true;
                Step::Stale
            }
            Ok(Some(last)) => {
                self.set_mark(&thread.id, last);
                self.pins.acknowledged(&thread.id, last);
                self.lanes.succeeded(&thread.id);
                if last >= thread.last_seq {
                    Step::Done
                } else {
                    Step::More
                }
            }
            Ok(None) => {
                self.marks = None;
                Step::Stop(Outcome::Off)
            }
            Err(error) => match code(&error) {
                // Gateway has fewer events than the mark says (the owner deleted them in an app, say).
                Some("seq_gap") => {
                    self.stale = true;
                    Step::Stale
                }
                // Gateway keeps another copy of an event: it never changes a stored event, and the machine never
                // deletes history to replace it. Gateway's number is past the mark: read it, and wait in case not.
                Some("event_conflict") => {
                    self.stale = true;
                    Step::Thread(error)
                }
                _ => match scope(&error) {
                    Scope::Machine(outcome) => Step::Stop(outcome),
                    Scope::Thread => Step::Thread(error),
                },
            },
        }
    }

    /// The thread waits on its own; the log says so once, until a call for it succeeds.
    fn wait_alone(&mut self, id: &str, error: &Error) {
        if self.lanes.failed(id, Instant::now()) {
            eprintln!("nexus-host: cloud history waits to send thread {id}: {error}");
        }
    }

    fn mark(&self, id: &str) -> i64 {
        self.marks
            .as_ref()
            .and_then(|marks| marks.get(id).copied())
            .unwrap_or(0)
    }

    fn set_mark(&mut self, id: &str, last: i64) {
        if let Some(marks) = self.marks.as_mut() {
            marks.insert(id.to_string(), last);
        }
    }

    fn forget(&mut self, id: &str) {
        if let Some(marks) = self.marks.as_mut() {
            marks.remove(id);
        }
        self.lanes.succeeded(id);
        self.pins.forget(id);
    }
}

fn code(error: &Error) -> Option<&str> {
    match error {
        Error::Core(error) => error.code.as_deref(),
        Error::Transport(_) => None,
    }
}

/// Whom a failed call is about. Gateway out of reach, busy or refusing the machine stops every thread alike. Any other
/// answer is about the thread the call named, such as a batch Gateway cannot take or an error while it stored one.
fn scope(error: &Error) -> Scope {
    let Error::Core(error) = error else {
        return Scope::Machine(Outcome::Failed);
    };
    if error.code.as_deref() == Some("cloud_history_full") {
        return Scope::Machine(Outcome::Full);
    }
    match error.status {
        401 | 403 | 404 => Scope::Machine(Outcome::Refused),
        408 | 429 | 502 | 503 | 504 => Scope::Machine(Outcome::Failed),
        _ => Scope::Thread,
    }
}

/// A failed call about the whole machine (the list of marks).
fn failed(error: &Error) -> Outcome {
    match scope(error) {
        Scope::Machine(outcome) => outcome,
        Scope::Thread => Outcome::Failed,
    }
}

/// The wait after a round, and the backoff after it: doubles on each failure in a row, back to the first on success.
pub fn wait(outcome: Outcome, backoff: &mut Duration) -> Duration {
    match outcome {
        Outcome::Done => {
            *backoff = FIRST_BACKOFF;
            TICK
        }
        Outcome::Resync => Duration::ZERO,
        Outcome::Off | Outcome::Refused => RECHECK,
        Outcome::Full => FULL,
        Outcome::Failed | Outcome::Local => {
            let now = *backoff;
            *backoff = (now * 2).min(MOST_BACKOFF);
            now
        }
    }
}

fn said(outcome: Outcome) -> Option<&'static str> {
    match outcome {
        Outcome::Off => Some(OFF),
        Outcome::Failed => Some(RETRYING),
        Outcome::Refused => Some(REFUSED),
        Outcome::Full => Some(AT_CAP),
        Outcome::Local => Some(LOCAL),
        Outcome::Done | Outcome::Resync => None,
    }
}

/// Runs until the host stops (the caller aborts it). Logs each new state once, not each retry.
async fn run<L: Log, R: Remote>(log: L, remote: R, files: Arc<AgentFiles>, secrets: HistorySecrets) {
    let mut pusher = Pusher::with_secrets(log, remote, secrets);
    pusher.agent_files = Some(files);
    let mut backoff = FIRST_BACKOFF;
    let mut last_said = None;
    let mut resyncs = 0;
    loop {
        let outcome = pusher.round().await;
        let text = said(outcome);
        if text.is_some() && text != last_said {
            eprintln!("{}", text.unwrap_or_default());
        }
        if outcome != Outcome::Resync {
            last_said = text;
        }
        // Two disagreements in a row wait as a failure does, so a Gateway that keeps disagreeing is not called in a loop.
        resyncs = if outcome == Outcome::Resync { resyncs + 1 } else { 0 };
        let pause = if resyncs > 1 {
            wait(Outcome::Failed, &mut backoff)
        } else {
            wait(outcome, &mut backoff)
        };
        if outcome == Outcome::Refused {
            // A wake writes a fresh token and revokes the old: the long recheck ends at once, with a fresh token.
            crate::gateway::refused_wait(pause, || pusher.remote.token_changed()).await;
        } else {
            tokio::time::sleep(pause).await;
        }
    }
}

#[cfg(test)]
mod tests;
