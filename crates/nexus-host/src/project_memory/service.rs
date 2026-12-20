//! A cloud machine's project memory: which path each memory call of a session takes, and the call itself on the
//! synced path. One lock per project serializes pulls, reads and writes, so none sees another's half.
//!
//! The state route decides the path ([`route`]). Synced stays known: each pull would see a change. Today's path is
//! checked again after [`RECHECK`], so a project whose memory was turned on moves over. No answer is never taken for
//! today's path.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use nexus_client::project_memory::read_state;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::answers::{self, failed, unconfirmed};
use super::cache::Unavailable;
use super::operations::{Operations, Stage};
use super::ports::{Cache, Gateway};
use super::request;
use super::route::{self, State};
use super::sync::{self, Failed};
use super::write::{self, Call, Wrote};

/// How long today's path, or a denial, stands before the state route is asked again.
const RECHECK: Duration = Duration::from_secs(60);
/// The bound on one memory call: under the 30 seconds a session waits for its relayed call.
const BOUND: Duration = Duration::from_secs(25);

/// What the host does with a session's memory call.
#[derive(Debug, PartialEq)]
pub(crate) enum Handled {
    /// The tool's answer.
    Answer(Value),
    /// Today's path: the notes' copy, the app and the machine's queue.
    Legacy,
}

struct Held {
    cache: Box<dyn Cache>,
    operations: Operations,
    /// The records are on disk. Without them no write goes anywhere: a retry could not be told from a new change.
    durable: bool,
    /// Where the records live, while they did not open: each call tries them again.
    records: Option<std::path::PathBuf>,
    /// A purge or a void failed: it finishes before the next call is served.
    dirty: bool,
    known: Option<(State, Instant)>,
}

pub(crate) struct ProjectMemory {
    project: String,
    gateway: Box<dyn Gateway>,
    held: Mutex<Held>,
}

impl ProjectMemory {
    #[cfg(test)]
    pub(crate) fn new(project: &str, gateway: Box<dyn Gateway>, cache: Box<dyn Cache>, operations: Operations) -> Self {
        Self::with(project, gateway, cache, operations, true)
    }

    fn with(
        project: &str,
        gateway: Box<dyn Gateway>,
        cache: Box<dyn Cache>,
        operations: Operations,
        durable: bool,
    ) -> Self {
        Self {
            project: project.into(),
            gateway,
            held: Mutex::new(Held {
                cache,
                operations,
                durable,
                records: None,
                dirty: false,
                known: None,
            }),
        }
    }

    /// The machine's project memory, in `dir/project-memory/`: the shared cache and the operation records.
    ///
    /// A file that does not open never sends the project's calls to today's path. Without the cache, a synced
    /// project's calls answer "try again". Without the records, every write does, on either path.
    pub(crate) fn open(dir: &Path, project: &str, gateway: Box<dyn Gateway>) -> io::Result<Self> {
        use nexus_agent_memory::project::ProjectCache;
        let root = dir.join("project-memory");
        let cache: Box<dyn Cache> = match ProjectCache::open(&ProjectCache::path(&root, "machine", project)) {
            Ok(cache) => Box::new(cache),
            Err(error) => {
                eprintln!("project memory: {project}: the cache did not open: {error}");
                Box::new(Unavailable)
            }
        };
        let (operations, durable) = match Operations::open(&root.join("operations.sqlite")) {
            Ok(operations) => (operations, true),
            Err(error) => {
                eprintln!("project memory: {project}: the operation records did not open: {error}");
                let operations = Operations::in_memory().map_err(|error| io::Error::other(error.to_string()))?;
                (operations, false)
            }
        };
        let mut memory = Self::with(project, gateway, cache, operations, durable);
        if !durable {
            memory.held.get_mut().records = Some(root.join("operations.sqlite"));
        }
        Ok(memory)
    }

    /// A session's memory call `tool` with `arguments`, from session `thread`. `fresh`: the session's tools made its
    /// `operationId` (see [`Call::fresh`]).
    pub(crate) async fn call(
        &self,
        thread: &str,
        tool: &str,
        arguments: &Value,
        now_secs: u64,
        fresh: bool,
    ) -> Handled {
        // An answer Gateway gave this call, kept even if the bound ends during the pull after it.
        let settled = std::sync::Mutex::new(None);
        let call = Call {
            project: &self.project,
            thread,
            tool,
            arguments,
            now_secs,
            fresh,
        };
        if let Ok(handled) = tokio::time::timeout(BOUND, self.unbounded(&call, &settled)).await {
            return handled;
        }
        if let Some(answer) = settled.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
            return Handled::Answer(answer);
        }
        // Out of time. The lock went with the call, but another call may hold it now: never wait for it again.
        let answer = match self.held.try_lock() {
            Ok(held) => not_reached(&held.operations, &call),
            Err(_) => unsure(tool, &self.project, arguments),
        };
        Handled::Answer(answer)
    }

    async fn unbounded(&self, call: &Call<'_>, settled: &std::sync::Mutex<Option<Value>>) -> Handled {
        let (thread, tool, arguments, now_secs) = (call.thread, call.tool, call.arguments, call.now_secs);
        let mut held = self.held.lock().await;
        let held = &mut *held;
        let project = self.project.as_str();
        let write = tool != "recall";
        reopen(held);
        if write && !held.durable {
            return Handled::Answer(failed(answers::NOT_RECORDED, project, json!({ "retryable": true })));
        }
        if !self.clean(held) {
            return Handled::Answer(not_reached(&held.operations, call));
        }
        match self.state(held, write).await {
            State::Synced => {}
            legacy if legacy.legacy() => return recorded(&held.operations, project, thread, tool, arguments, now_secs),
            State::Denied => return Handled::Answer(denied(&held.operations, project, arguments)),
            _ => return Handled::Answer(not_reached(&held.operations, call)),
        }
        if !write {
            return match sync::pull(self.gateway.as_ref(), project, held.cache.as_mut(), &held.operations).await {
                Ok(generation) if self.void(held, generation) => {
                    Handled::Answer(recall(held.cache.as_ref(), arguments, project, generation))
                }
                Ok(_) => Handled::Answer(not_reached(&held.operations, call)),
                Err(Failed::Moved(moved)) => self.moved(held, moved, call).await,
                Err(failure) => {
                    self.failed_here(held, &failure);
                    eprintln!("project memory: {project}: a pull failed: {}", why(&failure));
                    Handled::Answer(not_reached(&held.operations, call))
                }
            };
        }
        match write::write(self.gateway.as_ref(), held.cache.as_mut(), &held.operations, call).await {
            Ok(Wrote::Answer(answer)) => {
                *settled.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(answer.clone());
                // A pull after it, so the next recall shows the change. The answer stands whatever this pull finds,
                // but a lost access or a purge it finds is applied now.
                match sync::pull(self.gateway.as_ref(), project, held.cache.as_mut(), &held.operations).await {
                    Ok(_) | Err(Failed::Unanswered(_)) => {}
                    Err(Failed::Moved(moved)) => {
                        self.settle(held, moved);
                    }
                    // A cleanup it left half done finishes before the next call.
                    Err(failure) => self.failed_here(held, &failure),
                }
                Handled::Answer(answer)
            }
            Ok(Wrote::Moved(moved)) => self.moved(held, moved, call).await,
            Err(failure) => {
                self.failed_here(held, &failure);
                eprintln!("project memory: {project}: a write failed here: {}", why(&failure));
                Handled::Answer(not_reached(&held.operations, call))
            }
        }
    }

    /// A pull before the session's next call: at the host's start, on a wake and at a session's launch. It also
    /// drops the records too old to try again.
    pub(crate) async fn refresh(&self, now_secs: u64) {
        let mut held = self.held.lock().await;
        let held = &mut *held;
        reopen(held);
        let _ = held.operations.prune(now_secs);
        if !self.clean(held) || self.state(held, false).await != State::Synced {
            return;
        }
        let project = self.project.as_str();
        match sync::pull(self.gateway.as_ref(), project, held.cache.as_mut(), &held.operations).await {
            Ok(generation) => {
                self.void(held, generation);
            }
            Err(Failed::Moved(moved)) => {
                self.settle(held, moved);
            }
            Err(failure) => {
                self.failed_here(held, &failure);
                eprintln!("project memory: {project}: a pull failed: {}", why(&failure));
            }
        }
    }

    /// Finishes a cleanup that failed before: every recorded text and every cached note go, and the state route is
    /// asked again, since the cache no longer knows this machine may read. False while it still fails.
    fn clean(&self, held: &mut Held) -> bool {
        if !held.dirty {
            return true;
        }
        if purge(held).is_err() {
            return false;
        }
        held.dirty = false;
        held.known = None;
        true
    }

    /// A failure on this machine (the records or the cache) may have left a cleanup half done, such as the one after
    /// a generation refusal: the full purge runs before the next call is served.
    fn failed_here(&self, held: &mut Held, failure: &Failed) {
        if matches!(failure, Failed::Local(_)) {
            held.dirty = true;
        }
    }

    /// Every record older than `generation` is void and keeps no text. False, with the cleanup left for the next call,
    /// when that fails.
    fn void(&self, held: &mut Held, generation: u64) -> bool {
        match held.operations.void_before(generation) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("project memory: {}: old records did not clear: {error}", self.project);
                held.dirty = true;
                false
            }
        }
    }

    /// The project's state: the one known, or the state route's answer. A write never relies on a known today's path:
    /// the project's memory may have been turned on since, so the state route is asked again.
    async fn state(&self, held: &mut Held, write: bool) -> State {
        if let Some((state, at)) = held.known
            && (state == State::Synced || (at.elapsed() < RECHECK && !(write && state.legacy())))
        {
            return state;
        }
        let state = match self.gateway.state(&self.project).await {
            Ok(reply) => match route::state(reply.status, reply.code()) {
                State::Synced => self.synced(held, &reply.body),
                other => other,
            },
            Err(_) => State::Unknown,
        };
        self.settle(held, state)
    }

    /// The state route's body, read strictly: only Gateway's own words decide the path.
    fn synced(&self, held: &mut Held, body: &Value) -> State {
        let enabled = body["enabled"].as_bool();
        let read = body["access"]["read"].as_bool();
        let generation = body["generation"].as_u64();
        match (enabled, read, generation) {
            (Some(false), ..) => State::Off,
            (Some(true), Some(false), Some(_)) => State::Denied,
            (Some(true), Some(true), Some(generation)) => {
                // The cache learns the generation first (a purge since drops its notes), then shows nothing until it
                // knows this machine may read.
                if !self.void(held, generation) {
                    return State::Unknown;
                }
                let write = read_state(body).access.write;
                let allowed = held
                    .cache
                    .observe_generation(generation)
                    .and_then(|()| held.cache.fence())
                    .and_then(|fence| held.cache.allow(fence, write));
                match allowed {
                    Ok(()) => State::Synced,
                    Err(error) => {
                        eprintln!(
                            "project memory: {}: the cache did not take access: {error}",
                            self.project
                        );
                        State::Unknown
                    }
                }
            }
            _ => {
                eprintln!("project memory: {}: the state Gateway sent did not read", self.project);
                State::Unknown
            }
        }
    }

    /// Takes `state` as known, and answers the state that stands. Off and Denied take the project's notes off the
    /// machine first. If that fails the state stays unknown, so no call takes today's path, and the cleanup finishes
    /// before the next call is served.
    fn settle(&self, held: &mut Held, state: State) -> State {
        let state = if state.purges() {
            match purge(held) {
                Ok(()) => state,
                Err(error) => {
                    eprintln!(
                        "project memory: {}: the notes did not leave the machine: {error}",
                        self.project
                    );
                    held.dirty = true;
                    State::Unknown
                }
            }
        } else {
            state
        };
        if held.known.map(|(known, _)| known) != Some(state) {
            eprintln!("project memory: {}: {state:?}", self.project);
        }
        held.known = (state != State::Unknown).then(|| (state, Instant::now()));
        state
    }

    /// A pull or a write found the project moved. Today's path is taken only once the state route itself says so: a
    /// missing route on a pull may be a proxy's.
    async fn moved(&self, held: &mut Held, moved: State, call: &Call<'_>) -> Handled {
        let (thread, tool, arguments, now_secs) = (call.thread, call.tool, call.arguments, call.now_secs);
        let mut standing = self.settle(held, moved);
        if standing.legacy() {
            held.known = None;
            standing = self.state(held, true).await;
        }
        let project = self.project.as_str();
        match standing {
            legacy if legacy.legacy() => recorded(&held.operations, project, thread, tool, arguments, now_secs),
            State::Denied => Handled::Answer(denied(&held.operations, project, arguments)),
            _ => Handled::Answer(not_reached(&held.operations, call)),
        }
    }
}

/// Opens the records that did not open before. They hold the text a purge must clear, so until they open every purge
/// stays pending. Pulls meanwhile cleared deleted notes from the stand-in only: the records keep text only for the notes
/// the cache still holds before they are used, and none at all when the cache does not read.
fn reopen(held: &mut Held) {
    let Some(path) = held.records.as_ref() else {
        return;
    };
    let Ok(operations) = Operations::open(path) else {
        return;
    };
    let cleared = match held.cache.notes() {
        Ok(live) => operations.keep_only(live.iter().map(|note| note.id.as_str())),
        Err(_) => operations.purge_text(),
    };
    if cleared.is_err() {
        return;
    }
    held.operations = operations;
    held.durable = true;
    held.records = None;
}

/// Every recorded text first, then the cached notes: a crash in between leaves less text, never more. While the
/// records on disk did not open, it fails: clearing the stand-in would leave their text.
fn purge(held: &mut Held) -> Result<(), String> {
    reopen(held);
    if !held.durable {
        return Err("the operation records are not open".into());
    }
    held.operations.purge_text().map_err(|error| error.to_string())?;
    held.cache.purge_notes().map_err(|error| error.to_string())
}

/// `recall` on the cache as the pull left it.
fn recall(cache: &dyn Cache, arguments: &Value, project: &str, generation: u64) -> Value {
    match cache.notes().and_then(|notes| Ok((notes, cache.instance()?))) {
        Ok((notes, binding)) => match answers::recall(&notes, arguments, project, generation, &binding) {
            Ok(found) => answers::done(found, project),
            Err(message) => failed(&message, project, json!({})),
        },
        Err(error) => {
            eprintln!("project memory: {project}: the cache did not read: {error}");
            failed(answers::UNREACHABLE, project, json!({ "retryable": true }))
        }
    }
}

/// On today's path, a write this host already sent to Gateway is never sent there too: it answers from its record. A
/// record it cannot read, one too old to have been kept, or one of another change sends nothing either way.
fn recorded(
    operations: &Operations,
    project: &str,
    thread: &str,
    tool: &str,
    arguments: &Value,
    now_secs: u64,
) -> Handled {
    let Some(operation) = arguments[nexus_workbench::memory::OPERATION_ID].as_str() else {
        return Handled::Legacy;
    };
    if tool != "recall"
        && let Err(message) = request::fresh(operation, now_secs)
    {
        return Handled::Answer(failed(&message, project, json!({})));
    }
    let record = match operations.get(operation) {
        Ok(Some(record)) => record,
        Ok(None) => return Handled::Legacy,
        Err(error) => {
            eprintln!("project memory: {project}: a record did not read: {error}");
            return Handled::Answer(failed(answers::NOT_RECORDED, project, json!({ "retryable": true })));
        }
    };
    if record.thread != thread {
        return Handled::Answer(failed(answers::NOT_THIS_SESSION, project, json!({})));
    }
    if !write::same_change(&record, tool, arguments) {
        return Handled::Answer(failed(answers::OTHER_CHANGE, project, json!({})));
    }
    // "Saved" is never repeated here: the project's memory is off or absent now, so nothing can check it again.
    Handled::Answer(match (record.stage, record.answer) {
        (Stage::Refused, Some(answer)) => answer,
        (Stage::Void, _) => failed(answers::VOID, project, json!({})),
        _ => failed(answers::UNKNOWN_NOW, project, json!({})),
    })
}

/// No answer settled the call. A write sent and not settled may have committed, so a retry with its `operationId` is
/// safe. An answer stored before is not repeated: this call could not check access or the generation again. Anything
/// else was not sent, and a new call is a new change.
fn not_reached(operations: &Operations, call: &Call<'_>) -> Value {
    let project = call.project;
    let record = call.arguments[nexus_workbench::memory::OPERATION_ID]
        .as_str()
        .and_then(|operation| operations.get(operation).ok().flatten())
        .filter(|record| record.thread == call.thread && write::same_change(record, call.tool, call.arguments));
    match record.map(|record| (record.stage, record.id)) {
        Some((Stage::Pending, id)) => unconfirmed(&id, project),
        Some((Stage::Void, _)) => failed(answers::VOID, project, json!({})),
        Some(_) => failed(answers::UNCHECKED, project, json!({ "retryable": true })),
        None => failed(answers::UNREACHABLE, project, json!({ "retryable": true })),
    }
}

/// This machine may no longer read the project's memory. A write sent before may still have committed.
fn denied(operations: &Operations, project: &str, arguments: &Value) -> Value {
    let pending = arguments[nexus_workbench::memory::OPERATION_ID]
        .as_str()
        .and_then(|operation| operations.get(operation).ok().flatten())
        .is_some_and(|record| record.stage == Stage::Pending);
    let message = if pending {
        answers::DENIED_UNKNOWN
    } else {
        answers::DENIED
    };
    failed(message, project, json!({}))
}

/// Out of time while another call holds the project. A write with an `operationId` may have been sent; its retry with
/// the same ID is safe either way. Anything else was not.
fn unsure(tool: &str, project: &str, arguments: &Value) -> Value {
    match arguments[nexus_workbench::memory::OPERATION_ID].as_str() {
        Some(operation) if tool != "recall" => unconfirmed(operation, project),
        _ => failed(answers::UNREACHABLE, project, json!({ "retryable": true })),
    }
}

/// A failure's words for the log: never a note's text.
fn why(failure: &Failed) -> &str {
    match failure {
        Failed::Unanswered(why) | Failed::Local(why) => why,
        Failed::Moved(_) => "the project's state changed",
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
