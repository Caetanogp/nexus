//! Exit notices for watched `terminal_run` commands.
//!
//! A watched command delivers at most one Nexus notice through [`Workbench::steer_notice`] when its process exits,
//! unless an agent `terminal_read` is waiting or already read the ended status. There is no wake-up limit unless the
//! person sets one ([`WatchNoticeLimit`]). A set limit applies to each session until the person types a message, or
//! the session's parent sends it one. `terminal_run` refuses a watch when the limit leaves no room, and says so in its
//! result. When the session's agent stopped meanwhile, the notice starts it again as a turn Nexus logs in its own
//! name, unless the session is halted or archived.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use super::{Execution, State, Terminals};
use crate::event::{SessionAgent, WbEvent};
use crate::harness::harness;
use crate::{WatchNoticeLimit, Workbench};

#[path = "watch_queue.rs"]
mod queue;
#[path = "watch_redeliver.rs"]
pub(crate) mod redeliver;
#[path = "watch_restart.rs"]
pub(crate) mod restart;
#[path = "watch_silence.rs"]
pub(crate) mod silence;
#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;

pub(crate) use queue::{Deliver, ExitQueue};

/// Where a command goes when its notice is due ([`ExitQueue`]).
pub(crate) type Exited = Arc<ExitQueue>;

/// The row for the first notice dropped at the current cap. Repeat drops at that cap write nothing.
/// It never matches the notice texts other readers look for ([`Workbench::steer_notice`]).
pub(crate) const BUDGET_SPENT: &str = "This session reached its wake-up limit for watched commands. Send a message to let watched commands wake it again.";

/// What `terminal_run` returns as `watchNote` when it refuses a watch: the command runs, and no notice will come.
pub(crate) const WATCH_REFUSED: &str = "This session reached its wake-up limit for watched commands, so no notice will come when this command exits. Read it with terminal_read. A message from the person, or from the parent session, lets watched commands wake this session again.";

/// One command's exit notice and what the agent's reads saw of it. The execution's state lock guards it.
#[derive(Default)]
pub(super) struct Watch {
    /// `terminal_run` asked for one exit notice.
    pub(super) requested: bool,
    /// The process exited.
    exited: bool,
    /// The notice was claimed for delivery, or cancelled.
    done: bool,
    /// Agent `terminal_read` calls waiting on the command now. While one waits, it returns the end instead.
    readers: usize,
    /// An agent read or retry returned the ended status, so the agent knows already.
    seen_end: bool,
    /// The notice was claimed and is being sent: its turn is not started yet, and may never start.
    delivering: bool,
    /// The session was told the running command printed nothing for a while ([`silence`]).
    pub(super) quiet_told: bool,
}

impl Watch {
    fn due(&self) -> bool {
        self.requested && self.exited && !self.done && self.readers == 0 && !self.seen_end
    }

    /// A notice from this command can still wake the agent. One being delivered counts whatever the budget says: its
    /// slot is taken before its turn exists. Otherwise the command asked for one, the session's budget has `room`, and
    /// the command is `alive` (staged, starting or running, and not kept running for the person; a declined or denied
    /// command never exits). A waiting read returns the end itself, so a command that ended under one sends no notice.
    pub(super) fn pending(&self, alive: bool, room: bool) -> bool {
        let coming = if self.exited { self.readers == 0 } else { alive };
        self.requested && !self.seen_end && (self.delivering || (room && !self.done && coming))
    }

    /// The notice is sent, or it was not.
    pub(super) fn delivered(&mut self) {
        self.delivering = false;
    }

    /// The process exited. True when the notice is due now.
    pub(super) fn exit(&mut self) -> bool {
        self.exited = true;
        self.due()
    }

    pub(super) fn saw_end(&mut self) {
        self.seen_end = true;
    }

    /// No notice for this command, whatever happens next.
    pub(super) fn cancel(&mut self) {
        self.done = true;
    }

    /// Marks the notice sent. False when it is not due.
    fn claim(&mut self) -> bool {
        let due = self.due();
        self.done |= due;
        self.delivering |= due;
        due
    }
}

/// Holds back the exit notice while an agent `terminal_read` waits: that read returns the end itself. A read that
/// returns early, fails or is cancelled releases it on drop, and the notice goes out if the command ended meanwhile.
pub(super) struct ReaderGuard {
    entry: Arc<Execution>,
    runtime: Option<tokio::runtime::Handle>,
    armed: bool,
}

impl ReaderGuard {
    pub(super) fn new(entry: Arc<Execution>) -> Self {
        Self {
            entry,
            runtime: tokio::runtime::Handle::try_current().ok(),
            armed: false,
        }
    }

    pub(super) fn arm(&mut self, state: &mut State) {
        if !self.armed {
            state.watch.readers += 1;
            self.armed = true;
        }
    }
}

impl Drop for ReaderGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.entry.state();
        state.watch.readers = state.watch.readers.saturating_sub(1);
        if state.watch.due() {
            self.entry.notify_exit(self.runtime.as_ref());
        }
    }
}

#[derive(Default)]
struct Counter {
    sent: usize,
    epoch: u64,
    /// The cap at which the latest drop row was written this period.
    drop_noted_at: Option<usize>,
}

/// What the budget allows for one notice.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// Send it. The epoch lets a failed delivery refund the slot.
    Taken(u64),
    /// The budget is spent and the previous drop row was for a different cap or period.
    FirstDrop,
    /// The budget is spent and the person was told already.
    Dropped,
}

/// Per-session notice budget, reset when the person types a message or the session's parent sends it one.
#[derive(Default)]
pub(super) struct Budget {
    threads: HashMap<String, Counter>,
}

impl Budget {
    /// Reserves one notice slot for `thread`, or reports a drop when the budget is spent.
    pub(super) fn try_take(&mut self, thread: &str, limit: WatchNoticeLimit) -> Slot {
        let entry = self.threads.entry(thread.into()).or_default();
        let cap = limit.cap();
        if cap.is_none_or(|cap| entry.sent < cap) {
            entry.sent = entry.sent.saturating_add(1);
            return Slot::Taken(entry.epoch);
        }
        Self::drop_slot(entry, cap)
    }

    /// Checks `thread`'s budget when `terminal_run` asks for a watch, and takes no slot. None: there is room. Else the
    /// watch is refused, and the drop counts as one at the exit would ([`Budget::try_take`]).
    pub(super) fn refuse(&mut self, thread: &str, limit: WatchNoticeLimit) -> Option<Slot> {
        let entry = self.threads.entry(thread.into()).or_default();
        let cap = limit.cap();
        if cap.is_none_or(|cap| entry.sent < cap) {
            return None;
        }
        Some(Self::drop_slot(entry, cap))
    }

    fn drop_slot(entry: &mut Counter, cap: Option<usize>) -> Slot {
        if std::mem::replace(&mut entry.drop_noted_at, cap) == cap {
            Slot::Dropped
        } else {
            Slot::FirstDrop
        }
    }

    /// Returns a reserved slot when delivery fails, unless a reset happened in between.
    pub(super) fn refund(&mut self, thread: &str, epoch: u64) {
        if let Some(entry) = self.threads.get_mut(thread)
            && entry.epoch == epoch
        {
            entry.sent = entry.sent.saturating_sub(1);
        }
    }

    /// Resets `thread`'s budget after the person types a message.
    pub(super) fn reset(&mut self, thread: &str) {
        let entry = self.threads.entry(thread.into()).or_default();
        entry.sent = 0;
        entry.drop_noted_at = None;
        entry.epoch = entry.epoch.wrapping_add(1);
    }

    /// Whether `thread` can still be sent a notice: [`Budget::try_take`] would take a slot.
    pub(super) fn has_room(&self, thread: &str, limit: WatchNoticeLimit) -> bool {
        let sent = self.threads.get(thread).map_or(0, |entry| entry.sent);
        limit.cap().is_none_or(|cap| sent < cap)
    }

    pub(super) fn remove(&mut self, thread: &str) {
        self.threads.remove(thread);
    }

    pub(super) fn clear(&mut self) {
        self.threads.clear();
    }

    #[cfg(test)]
    fn tracks(&self, thread: &str) -> bool {
        self.threads.contains_key(thread)
    }
}

impl Terminals {
    fn watch_budget<T>(&self, use_budget: impl FnOnce(&mut Budget) -> T) -> T {
        use_budget(&mut self.0.lock().unwrap_or_else(|p| p.into_inner()).watch_budget)
    }

    /// The person typed a message in session `thread`, or its parent session sent it one: it gets its full notice
    /// budget again.
    pub(crate) fn reset_watch_budget(&self, thread: &str) {
        self.watch_budget(|budget| budget.reset(thread));
    }

    /// `terminal_run` asks for a watch in session `thread`: None when its budget has room ([`Budget::refuse`]).
    pub(super) fn refuse_watch(&self, thread: &str, limit: WatchNoticeLimit) -> Option<Slot> {
        self.watch_budget(|budget| budget.refuse(thread, limit))
    }

    /// The sessions in `scope` with a watched command still running: each holds the machine, and the idle reaper
    /// keeps its agent, whose exit notice wakes it ([`crate::lease::Work::Watch`]).
    pub(crate) fn watched_running(&self, scope: &str) -> std::collections::HashSet<String> {
        let registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        registry
            .entries
            .iter()
            .filter(|entry| {
                entry.scope == scope && {
                    let state = entry.state();
                    state.watch.requested && !state.watch.done && state.info.runs()
                }
            })
            .map(|entry| entry.thread.clone())
            .collect()
    }
}

impl Terminals {
    /// [`Terminals::pending_watch_command`]'s label alone.
    #[cfg(test)]
    pub(crate) fn pending_watch(&self, scope: &str, thread: &str, limit: WatchNoticeLimit) -> Option<String> {
        self.pending_watch_command(scope, thread, limit).map(|(_, label)| label)
    }

    /// The watched command of session `thread` whose notice can still wake it: its id, and its label for a parent to
    /// read (its name, or its id, and "awaiting approval" when the person has not answered it). None: no notice will
    /// come. While one can, an idle linked session is still at work ([`Watch::pending`]). With several, the most
    /// recently started one: the command the session waits on now, not an older one still in flight.
    pub(crate) fn pending_watch_command(
        &self,
        scope: &str,
        thread: &str,
        limit: WatchNoticeLimit,
    ) -> Option<(String, String)> {
        let registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let room = registry.watch_budget.has_room(thread, limit);
        let pending = registry.entries.iter().enumerate().filter_map(|(order, entry)| {
            if entry.scope != scope || entry.thread != thread {
                return None;
            }
            let state = entry.state();
            let alive = (state.info.runs() || state.info.status == "awaitingUser") && !state.keep_running;
            if state.info.interactive || !state.watch.pending(alive, room) {
                return None;
            }
            let name = match notice_name(&state.info.for_agent().name).as_str() {
                "" => state.info.id.clone(),
                name => name.to_string(),
            };
            let started = state.info.started_at.unwrap_or(state.info.created_at);
            let label = if state.info.status == "awaitingUser" {
                format!("{name} (awaiting approval)")
            } else {
                name
            };
            Some(((started, order), (state.info.id.clone(), label)))
        });
        pending.max_by_key(|(key, _)| *key).map(|(_, command)| command)
    }

    /// Why no exit notice reached the session for command `id`, when Nexus knows. The session's wake-up limit counts
    /// when its budget has no room now.
    pub(crate) fn no_notice(&self, thread: &str, id: &str, limit: WatchNoticeLimit) -> Option<NoNotice> {
        let registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        registry
            .no_notice
            .get(id)
            .copied()
            .or_else(|| (!registry.watch_budget.has_room(thread, limit)).then_some(NoNotice::Limit))
    }

    fn missed(&self, id: &str, why: NoNotice) {
        let mut registry = self.0.lock().unwrap_or_else(|p| p.into_inner());
        registry.no_notice.insert(id.into(), why);
    }

    /// Command `id` of session `thread` as it is now, live or from history.
    pub(crate) fn command_info(&self, scope: &str, thread: &str, id: &str) -> Option<super::Info> {
        self.history(scope, thread).ok()?.into_iter().find(|info| info.id == id)
    }
}

/// Why no exit notice reached a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoNotice {
    /// The session's wake-up limit for watched commands was spent.
    Limit,
    /// Its agent was not running, or the session was halted, when the notice was due.
    Undelivered,
    /// The notice went, and went again, but no turn read it ([`redeliver`]).
    Unread,
}

impl NoNotice {
    /// The sentence a parent reads.
    pub(crate) fn why(self) -> &'static str {
        match self {
            NoNotice::Limit => "No notice reached it: the session reached its wake-up limit for watched commands.",
            NoNotice::Undelivered => {
                "No notice reached it: its agent was not running, or the session was halted, when the command ended."
            }
            NoNotice::Unread => "No notice reached it: its turns ended before it read the notice, even after retries.",
        }
    }
}

/// Snapshot of a watched command taken when it exits, ready to format as a notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WatchExit {
    pub(crate) scope: String,
    pub(crate) thread: String,
    pub(crate) id: String,
    pub(crate) status: String,
    pub(crate) exit_code: Option<u32>,
    /// The name the agent may see (`Info::for_agent`), cleaned for a sentence by [`notice_name`]. Empty: none.
    pub(crate) name: String,
}

/// The characters of a command's name a notice keeps.
const NAME_MAX_CHARS: usize = 60;

/// Cleans a command's name for a sentence: its first line, control, invisible and text-direction characters as
/// spaces, runs of whitespace as one, trimmed, and at most [`NAME_MAX_CHARS`] characters with "..." when cut. A double
/// quote becomes a single quote, so the name cannot break the quotes around it. Names are already cut to 48 characters
/// when they are staged or renamed; this cap keeps the notice short if that ever changes.
pub(crate) fn notice_name(raw: &str) -> String {
    let line = raw.split('\n').next().unwrap_or_default();
    let spaced: String = line
        .chars()
        .map(|ch| match ch {
            '"' => '\'',
            // Zero-width characters, the direction marks and embeddings, the direction isolates, and the BOM.
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' => ' ',
            ch if ch.is_control() => ' ',
            ch => ch,
        })
        .collect();
    let name = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() <= NAME_MAX_CHARS {
        return name;
    }
    let cut: String = name.chars().take(NAME_MAX_CHARS).collect();
    format!("{}...", cut.trim_end())
}

/// Error returned when an agent whose driver cannot steer mid-turn passes `watch: true` to `terminal_run`.
pub(crate) fn unsupported_error() -> String {
    let supported: Vec<&str> = SessionAgent::ALL
        .into_iter()
        .filter(|agent| harness(*agent).session_features().steers_mid_turn)
        .map(|agent| harness(agent).label())
        .collect();
    let support_sentence = match supported.as_slice() {
        [] => "No agents support it yet.".to_string(),
        [only] => format!("Only {only} can support it."),
        [first @ .., last] => format!("Only {} and {last} can support it.", first.join(", ")),
    };
    format!(
        "terminal_watch_unsupported: This agent run does not support watch on terminal_run. \
         {support_sentence} Read the command with terminal_read instead."
    )
}

/// Which command ended and how, as a sentence. Only `process::Control::Stop` ends a command `interrupted`: the
/// person's Stop or Close (`stop` and `close` ops), a sign-in or scope change (`Terminals::clear`,
/// `Terminals::context`), or deleting its session (`close_thread`, which cancels the notice first). Stop hangs up and
/// then kills the process, and a process killed by a signal reports code 1, which says nothing: the sentence leaves
/// the code out. `terminal_interrupt` only sends Ctrl-C, so the command's own exit decides its status and code. One
/// whose exit status could not be read ends `failed` with none.
fn ended(exit: &WatchExit) -> String {
    let command = match exit.name.as_str() {
        "" => exit.id.clone(),
        name => format!("\"{name}\" ({})", exit.id),
    };
    let how = match (exit.exit_code, exit.status.as_str()) {
        (Some(_), "interrupted") => "was stopped".to_string(),
        (Some(code), _) => format!("exited with code {code}"),
        (None, _) => "ended without an exit code".to_string(),
    };
    format!("The watched command {command} {how}.")
}

/// What the notice the agent gets says after how the command ended.
const READ_IT: &str = " Read its output with terminal_read.";
/// What the row for a notice the agent could not take says after how the command ended.
const NOT_TOLD: &str =
    " The agent was not told: the session was halted or its agent was not running. Send a message to tell it.";
/// What the row for a notice no turn read says, after Nexus sent it again ([`redeliver::RESENDS`]).
const NOT_READ: &str = " The agent was not told: its turns ended before it read the notice. Send a message to tell it.";

/// The notice the agent gets: the command's name, id and how it ended, never its output.
pub(crate) fn format_notice(exit: &WatchExit) -> String {
    format!("{}{READ_IT}", ended(exit))
}

/// The transcript row for a notice the agent could not take, written for the person. It never matches the notice
/// texts other readers look for ([`Workbench::steer_notice`]).
pub(crate) fn undelivered_notice(exit: &WatchExit) -> String {
    format!("{}{NOT_TOLD}", ended(exit))
}

/// How a watched command ended, as its notice says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEnd {
    /// It exited with this code.
    Exited(u32),
    /// The person stopped it, or the session's scope changed.
    Stopped,
    /// Its exit status could not be read.
    NoCode,
}

/// A watched command's exit notice, read back from the transcript's `Notice` row, so the app can draw it as a step
/// and not as the sentence the agent reads. History keeps only the text, so the app reads it here, beside the
/// functions that write it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchNotice {
    /// The command's execution id.
    pub id: String,
    /// The name the agent saw, cleaned by [`notice_name`]; empty when it had none.
    pub name: String,
    pub end: WatchEnd,
    /// False for the row that says the agent was not told ([`undelivered_notice`]).
    pub delivered: bool,
}

/// Reads a notice written by [`format_notice`], [`undelivered_notice`] or [`redeliver::unread_notice`]; None for any
/// other text.
pub fn watch_notice(text: &str) -> Option<WatchNotice> {
    let rest = text.trim().strip_prefix("The watched command ")?;
    let (rest, delivered) = match rest.strip_suffix(READ_IT) {
        Some(rest) => (rest, true),
        None => (
            rest.strip_suffix(NOT_TOLD).or_else(|| rest.strip_suffix(NOT_READ))?,
            false,
        ),
    };
    let rest = rest.strip_suffix('.')?;
    // A name never holds a double quote (`notice_name`), so the first one after it closes it.
    let (name, id, how) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let (name, after) = quoted.split_once("\" (")?;
            let (id, how) = after.split_once(") ")?;
            (name, id, how)
        }
        None => {
            let (id, how) = rest.split_once(' ')?;
            ("", id, how)
        }
    };
    if id.is_empty() || id.contains(char::is_whitespace) {
        return None;
    }
    let end = match how {
        "was stopped" => WatchEnd::Stopped,
        "ended without an exit code" => WatchEnd::NoCode,
        how => WatchEnd::Exited(how.strip_prefix("exited with code ")?.parse().ok()?),
    };
    Some(WatchNotice {
        id: id.to_string(),
        name: name.to_string(),
        end,
        delivered,
    })
}

impl Execution {
    /// Queues the due notice for delivery on `runtime`: `steer_notice` needs Tokio. Called while the caller holds this
    /// execution's state lock, in the hold that published its end ([`ExitQueue`]). `process::start` takes `runtime`
    /// from its caller, and every caller runs on Tokio: the agent's `terminal_run` through the orchestra MCP server
    /// (`terminal::tools`), and the person's Run through `Workbench::terminal_guarded`, which the app calls from its
    /// runner's runtime (`code_run::CodeRunner::terminal_guarded`) and nexus-host from its server (`SERVICE_CALL`).
    /// Should one ever lack a runtime, the delivery writes the undelivered row instead of steering.
    pub(super) fn notify_exit(self: &Arc<Self>, runtime: Option<&tokio::runtime::Handle>) {
        let Some(queue) = &self.exited else {
            return;
        };
        queue.push(self.clone(), runtime);
    }

    /// Claims the exit notice if it is due, and takes its snapshot. Only the first call after the exit gets it.
    pub(super) fn take_watch_exit(&self) -> Option<WatchExit> {
        let mut state = self.state();
        if state.info.interactive || !state.watch.claim() {
            return None;
        }
        Some(WatchExit {
            scope: self.scope.clone(),
            thread: self.thread.clone(),
            id: state.info.id.clone(),
            status: state.info.status.clone(),
            exit_code: state.info.exit_code,
            // Through `for_agent`, so a private command is named "Private terminal" by the one rule that redacts it.
            name: notice_name(&state.info.for_agent().name),
        })
    }
}

impl Workbench {
    /// Delivers a watched command's exit notice to its session if scope, read state and budget allow it. A notice
    /// the agent cannot take leaves a row in the transcript, so the person sees that the agent was not told.
    pub(crate) fn deliver_terminal_watch(&self, entry: Arc<Execution>) {
        let Some(exit) = entry.take_watch_exit() else {
            return;
        };
        self.send_exit_notice(&exit);
        entry.state().watch.delivered();
        // A notice that did not start a turn leaves an idle linked session finished: its parent hears it now.
        self.watch_settled(&exit.thread);
    }

    /// A watched command's notice can no longer wake `thread_id` (or just did): shows its summary again and lets its
    /// parent offer the result of a session that was held for the notice.
    pub(crate) fn watch_settled(&self, thread_id: &str) {
        self.emit_summary(thread_id);
        self.child_moved(thread_id);
    }

    /// The watched command a notice of which can still wake `thread_id`, by id and label, so an idle linked session is
    /// still at work ([`Terminals::pending_watch_command`]). A halted session refuses notices, so none can wake it.
    pub(crate) fn watch_hold_command(&self, thread_id: &str, halted: bool) -> Option<(String, String)> {
        if halted {
            return None;
        }
        let terminals = &self.inner.terminals;
        terminals.pending_watch_command(&self.config().scope, thread_id, self.watch_notice_limit())
    }

    /// A lowered wake-up limit can leave a session with no notice to wait for: every running session shows it again
    /// and offers its result.
    pub(crate) fn watch_limit_changed(&self) {
        for (id, _) in self.all_live() {
            self.watch_settled(&id);
        }
    }

    fn send_exit_notice(&self, exit: &WatchExit) {
        if exit.scope != self.config().scope || !self.has_thread(&exit.thread) {
            return;
        }
        let thread_id = &exit.thread;
        // `steer_notice` needs Tokio. Without it the notice is not sent, and the row says so.
        if tokio::runtime::Handle::try_current().is_err() {
            eprintln!(
                "nexus-workbench: {thread_id}: no Tokio runtime, so the exit notice of watched command {} was not sent",
                exit.id
            );
            self.inner.terminals.missed(&exit.id, NoNotice::Undelivered);
            self.note_watch(thread_id, undelivered_notice(exit));
            return;
        }
        if catch_unwind(AssertUnwindSafe(|| self.send_watch(exit))).is_err() {
            eprintln!(
                "nexus-workbench: {thread_id}: sending the exit notice of watched command {} panicked",
                exit.id
            );
            self.inner.terminals.missed(&exit.id, NoNotice::Undelivered);
            self.note_watch(thread_id, undelivered_notice(exit));
        }
    }

    /// The wake-up limit in use for watched commands.
    pub fn watch_notice_limit(&self) -> WatchNoticeLimit {
        self.inner
            .config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .watch_notice_limit
    }

    /// Sends the notice within the session's budget, or writes the row that says why it was not sent.
    fn send_watch(&self, exit: &WatchExit) {
        let terminals = &self.inner.terminals;
        let thread_id = &exit.thread;
        let limit = self.watch_notice_limit();
        let epoch = match terminals.watch_budget(|budget| budget.try_take(thread_id, limit)) {
            Slot::Taken(epoch) => epoch,
            Slot::FirstDrop => {
                eprintln!(
                    "nexus-workbench: {thread_id}: the exit notice of watched command {} was dropped: the session's \
                     wake-up limit for watched commands was reached",
                    exit.id
                );
                terminals.missed(&exit.id, NoNotice::Limit);
                self.note_watch(thread_id, BUDGET_SPENT.into());
                return;
            }
            Slot::Dropped => {
                terminals.missed(&exit.id, NoNotice::Limit);
                return;
            }
        };
        if self.live(thread_id).is_none() && self.wake_for_watch(exit, epoch) {
            return;
        }
        let Err(error) = self.deliver_notice(
            thread_id,
            &format_notice(exit),
            crate::steered_notices::NoticeKind::Watch,
        ) else {
            return;
        };
        self.not_told(exit, epoch, &error.to_string());
    }

    /// The agent stopped while its watched command ran: the notice starts it again, as the watch promised. A halted,
    /// archived or closing session is not woken. False when it was not woken.
    fn wake_for_watch(&self, exit: &WatchExit, epoch: u64) -> bool {
        let Ok(Some(record)) = self.reader().thread(&exit.thread) else {
            return false;
        };
        let wakes = !self.shutting_down()
            && !record.summary.archived
            && crate::linked::Halt::of(&record).is_none()
            && self.in_scope(&record.scope);
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return false;
        };
        if !wakes {
            return false;
        }
        let (this, exit) = (self.clone(), exit.clone());
        runtime.spawn(async move {
            // The agent and the person read the same notice: no row in the person's name.
            let notice = format_notice(&exit);
            let context = crate::SendContext {
                by_nexus: Some(crate::ByNexus::Notice(notice.clone())),
                ..crate::SendContext::default()
            };
            if let Err(error) = this
                .send_with(&exit.thread, &notice, vec![], None, false, context)
                .await
            {
                this.not_told(&exit, epoch, &error.to_string());
            }
            this.watch_settled(&exit.thread);
        });
        true
    }

    /// The notice reached no agent: its wake-up goes back to the budget, and the transcript says the agent was not told.
    fn not_told(&self, exit: &WatchExit, epoch: u64, error: &str) {
        let terminals = &self.inner.terminals;
        let thread_id = &exit.thread;
        terminals.watch_budget(|budget| budget.refund(thread_id, epoch));
        terminals.missed(&exit.id, NoNotice::Undelivered);
        eprintln!(
            "nexus-workbench: {thread_id}: the exit notice of watched command {} was not delivered: {error}",
            exit.id
        );
        if !self.has_thread(thread_id) {
            terminals.watch_budget(|budget| budget.remove(thread_id));
            return;
        }
        self.note_watch(thread_id, undelivered_notice(exit));
    }

    /// `terminal_run` asked for a watch in `thread`. False: the budget is spent, so the watch is refused. The first
    /// refusal or drop of a budget period writes the row that says so, as a drop at the exit does.
    pub(super) fn admit_watch(&self, thread_id: &str) -> bool {
        match self.inner.terminals.refuse_watch(thread_id, self.watch_notice_limit()) {
            None => true,
            Some(Slot::FirstDrop) => {
                self.note_watch(thread_id, BUDGET_SPENT.into());
                false
            }
            Some(_) => false,
        }
    }

    /// Writes a watch row the agent is not sent, for the person to see.
    fn note_watch(&self, thread_id: &str, text: String) {
        if let Err(error) = self.append(thread_id, WbEvent::Notice { text }) {
            eprintln!("nexus-workbench: {thread_id}: {error}");
        }
    }
}
