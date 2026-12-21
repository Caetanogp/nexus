//! Code sessions, read from the Nexus app's own event log (`workbench.sqlite3`, through `nexus-workbench`'s store), so
//! the sidebar and the transcript show the same sessions as the Nexus app, live while it runs them.
//!
//! Reading needs no lock. Running sessions does: `code_run.rs` takes the store's lock (`run/workbench.lock`) when the
//! Nexus app does not hold it, and this reader then follows what this build's own agents write.

use std::collections::{BTreeMap, HashMap, HashSet};

use nexus_desktop_core::page_links;
use nexus_workbench::crew_fold::{CrewCounts, fold_crew};
#[cfg(test)]
use nexus_workbench::event::Decision;
use nexus_workbench::event::{NoticeKind, PermissionMode, SessionAgent, StoredEvent, TurnStatus, WbEvent};
use nexus_workbench::interrupt::interrupted_since_message;
use nexus_workbench::queued_delivery::Queue;
use nexus_workbench::session_scope::SessionScope;
use nexus_workbench::store::Store;
use nexus_workbench::subagent::{self, Nest, Slot};
use serde_json::Value;

mod account_moves;
pub mod cloud_children;
mod inbox_fold;
#[cfg(test)]
mod overview_tests;
mod source_memo;
mod subagents;
pub mod versions;
pub use subagents::{
    AgentEnd, AgentRow, Mark, NARROW_BELOW, group_split, group_summary, more_line, policy_of, span_label,
};

use crate::services::auto_preview::{self, Signal};

/// How many events the transcript reads at a time: the latest ones as a session opens, then a page more each time the
/// reader scrolls near its top (the Nexus app's `wb_thread_page` pages, `store.ts`'s `loadOlder`).
pub const EVENTS: usize = 600;

/// The local machine name used by Workbench surfaces.
pub const THIS_COMPUTER: &str = if cfg!(target_os = "macos") {
    "This Mac"
} else {
    "This computer"
};

/// A session's transcript as read: its blocks from event `start` to the end.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub queue: Queue,
    /// When the agent read each of the person's messages, by its `User` event (`WbEvent::Read`): the bubble's "Read".
    /// A message sent while nothing ran is read too; the Nexus agent and older logs say nothing.
    pub reads: BTreeMap<i64, i64>,
    pub context_estimate: nexus_workbench::context_breakdown::Estimate,
    pub blocks: Vec<Block>,
    /// The event each block starts at, by block: where a jump to an event lands ([`locate`]).
    pub starts: Vec<i64>,
    /// The last event's number, to tell when it changed.
    pub last: i64,
    /// The first event read; None while the session has none.
    pub start: Option<i64>,
    /// Older events exist before `start`.
    pub more: bool,
    /// What the turn still running has cost so far; None when no turn runs.
    pub turn_cost: Option<f64>,
    /// How long the session's prompt cache stays warm, from its usage events (`nexus_workbench::prompt_cache`).
    pub cache: nexus_workbench::prompt_cache::CacheClock,
    /// Server-start signals from the same event snapshot, for the local session's Browser.
    pub signals: Vec<Signal>,
    /// A turn ended interrupted since the person's last message (`nexus_workbench::interrupt`).
    pub interrupted: bool,
    /// What its sub-agents and background commands do, as the events read show (`nexus_workbench::crew_fold`).
    pub crew: CrewCounts,
    /// The person's messages that are versions of one message (an edit's), by their `User` events, oldest first
    /// ([`versions::message_versions`]).
    pub versions: Vec<Vec<i64>>,
}

impl Transcript {
    /// The transcript of `events`, oldest first, that hold every event from the first one's to the session's end.
    pub fn of(events: Vec<(i64, i64, WbEvent)>) -> Transcript {
        Self::fold(events, true)
    }

    /// Custom ACP records each prompt only when its runtime takes it from the queue.
    pub(crate) fn of_delivered(events: Vec<(i64, i64, WbEvent)>) -> Transcript {
        Self::fold(events, false)
    }

    fn fold(events: Vec<(i64, i64, WbEvent)>, track_queue: bool) -> Transcript {
        let queue = if track_queue {
            Queue::of(&events)
        } else {
            Queue::default()
        };
        let reads = reads(&events);
        let context_estimate =
            nexus_workbench::context_breakdown::Estimate::of(events.iter().map(|(_, _, event)| event));
        let cache = nexus_workbench::prompt_cache::CacheClock::of(events.iter().map(|(_, at, event)| (*at, event)));
        let start = events.first().map(|event| event.0);
        let last = events.last().map(|event| event.0).unwrap_or(0);
        let signals = auto_preview::signals(events.iter().map(|(seq, _, event)| (*seq, event)));
        let versions = versions::message_versions(events.iter().map(|(seq, _, event)| (*seq, event)));
        let stored: Vec<StoredEvent> = events
            .into_iter()
            .map(|(seq, at, event)| StoredEvent {
                thread_id: String::new(),
                seq,
                at,
                event,
            })
            .collect();
        // The agent only names the lead and its controls; the counts read the same for each.
        let crew = fold_crew(&stored, SessionAgent::Claude).counts;
        let interrupted = interrupted_since_message(&stored);
        let (blocks, starts, turn_cost) = read_blocks(
            stored.into_iter().map(|stored| (stored.seq, stored.at, stored.event)),
            track_queue,
        );
        Transcript {
            queue,
            reads,
            signals,
            context_estimate,
            blocks,
            starts,
            turn_cost,
            cache,
            last,
            start,
            // Event numbers start at 1 in each session.
            more: start.is_some_and(|start| start > 1),
            interrupted,
            crew,
            versions,
        }
    }
}

/// When the agent read each message: the first `Read` of its `User` event, at that event's time.
fn reads(events: &[(i64, i64, WbEvent)]) -> BTreeMap<i64, i64> {
    let mut reads = BTreeMap::new();
    for (_, at, event) in events {
        if let WbEvent::Read { seq } = event {
            reads.entry(*seq).or_insert(*at);
        }
    }
    reads
}

pub struct CodeStore {
    data: std::path::PathBuf,
    store: Store,
    scope: SessionScope,
    include_local: bool,
    /// What [`CodeStore::is_local_session`] and [`CodeStore::local_source`] read, until another connection writes the store.
    sources: source_memo::SourceMemo,
}

pub use crate::models::code_sessions::{Aside, CodeProject, CodeSession, SideChatActivity, Status};

/// Where a session works: its worktree, or its project's folder.
pub use nexus_workbench::reader::SessionFolder;

/// What the transcript shows lives in the models crate; this path keeps it where it was.
pub use crate::models::code_blocks::{Block, HandedOff, Todo, TodoStatus, ToolCall, ToolOutput};

/// The subsession a completed `start_session` call started: its answer's `session_id` when the person (or a saved
/// choice) picked a new session (`"choice": "new"`). None for "Do it here", a refusal or a failed call.
pub fn started_subsession(tool: &str, text: &str, failed: bool) -> Option<String> {
    if failed || !matches!(tool, "start_session" | "mcp__nexus_app__start_session") {
        return None;
    }
    let text = text.trim();
    // The answer as the agent got it; some agents hand it back inside a wrapper's text.
    let json = match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => &text[start..=end],
        _ => return None,
    };
    let answer: Value = serde_json::from_str(json).ok()?;
    if answer
        .get("choice")
        .and_then(Value::as_str)
        .is_some_and(|choice| choice != "new")
    {
        return None;
    }
    let id = answer.get("session_id")?.as_str()?.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

/// A `start_session` call that put its subsession in the cloud, as the parent's transcript tells it (board W2 of the
/// cloud subsessions design page).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudStart {
    /// Gateway took it (`"location": "cloud"` in the answer): the child starts on a machine of its own.
    Starting,
    /// The start was refused, with this reason. The call failed, so the parent's agent never waits on a child.
    Refused(String),
}

/// The codes only Gateway gives a refused start (`OrchError::gateway_code`): the tree's limits and its parent.
const GATEWAY_START_CODES: [&str; 3] = ["depth_limit", "fan_out_limit", "invalid_started_by"];

/// Whether `call` (a `tool` call with its result in) started a cloud subsession, or tried and was refused. A refusal
/// counts as a cloud one when the agent asked for the cloud (`location` in the input), the error names the cloud
/// (`location` in the error) or Gateway refused it. None for a local child.
pub fn cloud_start(tool: &str, call: &ToolCall) -> Option<CloudStart> {
    if !matches!(tool, "start_session" | "mcp__nexus_app__start_session") {
        return None;
    }
    let output = call.output.as_ref()?;
    let text = output.text.trim();
    let answer: Option<Value> = match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => serde_json::from_str(&text[start..=end]).ok(),
        _ => None,
    };
    let field = |name: &str| {
        answer
            .as_ref()
            .and_then(|answer| answer.get(name))
            .and_then(Value::as_str)
    };
    if !output.error {
        let started = started_subsession(tool, &output.text, false).is_some();
        return (started && field("location") == Some("cloud")).then_some(CloudStart::Starting);
    }
    let asked = call.input.get("location").and_then(Value::as_str) == Some("cloud");
    // The error names the place a refused start was to run in, such as Cloud picked on the start card.
    let placed = field("location") == Some("cloud");
    let gateway = field("code").is_some_and(|code| GATEWAY_START_CODES.contains(&code));
    if !asked && !placed && !gateway {
        return None;
    }
    // Claude Code wraps its own refusals in a tag, as the failed row strips it.
    let bare = text
        .strip_prefix("<tool_use_error>")
        .and_then(|inner| inner.strip_suffix("</tool_use_error>"))
        .unwrap_or(text);
    let reason = field("message").unwrap_or(bare).trim();
    Some(CloudStart::Refused(reason.to_owned()))
}

/// The todos in a TodoWrite's input (`timeline.ts` `parseTodos`); anything malformed is skipped.
pub fn parse_todos(input: &Value) -> Vec<Todo> {
    let Some(list) = input.get("todos").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let content = item.get("content")?.as_str()?.to_string();
            let status = match item.get("status").and_then(Value::as_str) {
                Some("completed") => TodoStatus::Completed,
                Some("in_progress") => TodoStatus::InProgress,
                _ => TodoStatus::Pending,
            };
            let active_form = item.get("activeForm").and_then(Value::as_str).map(str::to_string);
            Some(Todo {
                content,
                status,
                active_form,
            })
        })
        .collect()
}

/// The plan as the agent last wrote it, and whether it shows: something in it is not done yet, or it was finished in
/// the turn still running (`timeline.ts` `planVisible`). A rewind clears it.
#[derive(Default)]
struct PlanFold {
    todos: Vec<Todo>,
    /// The turn that wrote `todos`, counted from the log's start; None outside a turn.
    written_in: Option<usize>,
    turns: usize,
    running: bool,
}

impl PlanFold {
    fn apply(&mut self, event: &WbEvent) {
        match event {
            WbEvent::TurnStart { .. } => {
                self.turns += 1;
                self.running = true;
            }
            WbEvent::TurnEnd { .. } => self.running = false,
            WbEvent::Rewind { .. } => {
                self.todos.clear();
                self.written_in = None;
            }
            WbEvent::Tool {
                name,
                input,
                parent: None,
                ..
            } if name == "TodoWrite" => {
                self.todos = parse_todos(input);
                self.written_in = self.running.then_some(self.turns);
            }
            _ => {}
        }
    }

    fn visible(self) -> Option<Vec<Todo>> {
        let open = self.todos.iter().any(|todo| todo.status != TodoStatus::Completed);
        let this_turn = self.running && self.written_in == Some(self.turns);
        (!self.todos.is_empty() && (open || this_turn)).then_some(self.todos)
    }
}

impl CodeStore {
    /// The concrete local reader's immutable locator, independent of the visible route or current runner.
    pub fn store_source(&self) -> (&std::path::Path, &str) {
        (&self.data, self.scope.as_str())
    }
    /// The store for the sessions of `scope` (`<gateway>|<org>`), or `None` when the Nexus app has none on this computer.
    pub fn open(scope: impl Into<SessionScope>) -> Result<Option<CodeStore>, String> {
        match crate::paths::data_dir() {
            Some(dir) => Self::open_in(&dir, scope),
            None => Ok(None),
        }
    }

    /// [`CodeStore::open`] on the store in the data folder `dir`. For reads only (`local_store.rs`): it neither migrates
    /// nor writes, so it never waits for a running session's write lock.
    pub fn open_in(dir: &std::path::Path, scope: impl Into<SessionScope>) -> Result<Option<CodeStore>, String> {
        Ok(crate::local_store::open_in(dir)?.map(|store| CodeStore {
            data: dir.to_path_buf(),
            sources: source_memo::SourceMemo::new(&store),
            store,
            scope: scope.into(),
            include_local: false,
        }))
    }

    /// The desktop may show its own account-free ledger alongside the current organization.
    pub fn include_local(&mut self) {
        self.include_local = !self.scope.is_local();
        self.sources.clear();
    }

    /// Where session `thread_id` works, when it is a stored session of this scope that is not account-free: the
    /// store's part of a detached Files or Commands key. Read again only after another connection writes the store.
    pub fn local_source(&self, thread_id: &str) -> Option<SessionFolder> {
        self.sources.source(&self.store, thread_id, || {
            if self.is_local_session(thread_id) {
                return None;
            }
            self.summary(thread_id).ok()??;
            self.folder(thread_id).ok()
        })
    }

    /// Read again only after another connection writes the store.
    pub fn is_local_session(&self, thread: &str) -> bool {
        self.sources.local(&self.store, thread, || {
            self.store
                .scope_of(thread)
                .ok()
                .flatten()
                .is_some_and(|scope| SessionScope::decode(&scope).is_local())
        })
    }

    /// Session `thread_id` as it is stored, when it is in this scope, with the live fields the workbench last pushed
    /// (`live_fields.rs`). One indexed row, so it may run on the UI thread.
    pub fn summary(&self, thread_id: &str) -> Result<Option<nexus_workbench::event::ThreadSummary>, String> {
        Ok(self
            .store
            .thread(thread_id)
            .map_err(|error| error.to_string())?
            .filter(|record| {
                record.scope == self.scope.as_str()
                    || (self.include_local && SessionScope::decode(&record.scope).is_local())
            })
            .map(|record| live(record.summary)))
    }

    /// Scoped, indexed sequence baseline for a newly admitted Files owner; no event bodies are read.
    pub fn event_sequence(&self, thread_id: &str) -> Result<Option<i64>, String> {
        if self.summary(thread_id)?.is_none() {
            return Ok(None);
        }
        self.store
            .reader()
            .latest_event_seq(thread_id)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Where a session works, as the Nexus app finds it (`nexus_workbench::reader::folder`).
    pub fn folder(&self, thread_id: &str) -> Result<SessionFolder, String> {
        nexus_workbench::reader::folder(&self.store, thread_id)
    }

    /// The pull request linked to a session, as its topbar shows it: a review's, else the one opened from the app.
    pub fn pull_request(&self, thread_id: &str) -> Option<String> {
        let record = self.store.thread(thread_id).ok()??;
        CodeSession::of(record.summary).pull_request
    }

    /// A project's own folder, for the Workbench on the New session screen.
    pub fn project_folder(&self, project_id: &str) -> Result<std::path::PathBuf, String> {
        self.store
            .project(project_id)
            .map_err(|error| error.to_string())?
            .map(|project| project.path.into())
            .ok_or_else(|| "This project is gone.".to_string())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn projects(&self) -> Result<Vec<CodeProject>, String> {
        self.reader().projects()
    }

    /// A Send reader for the store's scans: transcripts, projects and search. Use it on the background executor only;
    /// debug builds assert that (`ui_thread`). The single-row reads above may run on the UI thread.
    pub fn reader(&self) -> CodeReader {
        CodeReader {
            reader: self.store.reader(),
            scope: self.scope.clone(),
            include_local: self.include_local,
        }
    }
}

/// A stored summary with the live fields the workbench last pushed for it (`live_fields.rs`).
fn live(mut thread: nexus_workbench::event::ThreadSummary) -> nexus_workbench::event::ThreadSummary {
    crate::live_fields::apply(&mut thread);
    thread
}

pub struct CodeReader {
    scope: SessionScope,
    include_local: bool,
    reader: nexus_workbench::store::Reader,
}

impl CodeReader {
    /// Point validation against this concrete scoped reader. No replacement store or runner is resolved.
    pub fn matches_session(&self, session: &str, created: i64, project: &str, folder: &SessionFolder) -> bool {
        let Some(record) = self.reader.thread(session).ok().flatten() else {
            return false;
        };
        if record.scope != self.scope.as_str()
            || record.summary.created_at != created
            || record.summary.project_id != project
        {
            return false;
        }
        let worktree = if record.summary.side_chat {
            let Some(source) = record.summary.source_thread_id.as_deref() else {
                return false;
            };
            let Some(parent) = self
                .reader
                .thread(source)
                .ok()
                .flatten()
                .filter(|parent| parent.scope == self.scope.as_str())
            else {
                return false;
            };
            parent.summary.worktree
        } else {
            record.summary.worktree
        };
        match worktree {
            Some(worktree) => {
                !worktree.removed
                    && std::path::Path::new(&worktree.path) == folder.path
                    && folder.base.as_deref() == Some(worktree.base.as_str())
            }
            None => {
                folder.base.is_none()
                    && self
                        .reader
                        .project_path(project)
                        .ok()
                        .flatten()
                        .is_some_and(|path| std::path::Path::new(&path) == folder.path)
            }
        }
    }

    /// The side conversations belonging to one parent, read on the background executor.
    pub fn side_chats(&self, parent: &str) -> Result<Vec<nexus_workbench::event::ThreadSummary>, String> {
        Ok(self
            .store()
            .threads(self.scope.as_str())
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|record| record.summary)
            .filter(|summary| summary.side_chat && summary.source_thread_id.as_deref() == Some(parent))
            .collect())
    }

    /// The store, for a read that scans: every read here may take milliseconds, so it never runs on the UI thread.
    #[track_caller]
    fn store(&self) -> &nexus_workbench::store::Reader {
        crate::ui_thread::assert_off("A Code store scan");
        &self.reader
    }

    /// The sessions whose prompts or answers hold every word of `typed` (3+ letters each), as (session id, the event, a line
    /// around the match with the match between `\u{2}` and `\u{3}`), the latest first (`wb_search`).
    pub fn search(&self, typed: &str, limit: usize) -> Result<Vec<(String, i64, String)>, String> {
        let additional_scope = self.include_local.then_some(SessionScope::local_text());
        Ok(self
            .store()
            .search_scopes(self.scope.as_str(), additional_scope, typed, limit)?
            .into_iter()
            .map(|hit| (hit.thread_id, hit.seq, hit.snippet))
            .collect())
    }

    fn visible_threads(&self) -> Result<Vec<nexus_workbench::store::ThreadRecord>, String> {
        let mut records = self.store().threads(self.scope.as_str())?;
        if self.include_local {
            records.extend(self.store().threads(SessionScope::local_text())?);
        }
        Ok(records)
    }

    /// The archived projects, by name: the sidebar's "Archived" group offers each one back.
    pub fn archived_projects(&self) -> Result<Vec<ArchivedProject>, String> {
        let projects = self.store().projects().map_err(|error| error.to_string())?;
        Ok(archived_projects(projects))
    }

    /// The sidebar's active projects and archived sessions, from one scoped thread snapshot.
    /// A project read failure still leaves the archived sessions available.
    pub fn overview(&self) -> (Result<Vec<CodeProject>, String>, Result<Vec<CodeSession>, String>) {
        self.overview_from(self.sidebar_threads(), HashMap::new())
    }

    pub async fn sidebar_overview(
        &self,
        local: Option<&crate::code_run::LocalSessions>,
    ) -> (Result<Vec<CodeProject>, String>, Result<Vec<CodeSession>, String>) {
        let epoch = local.and_then(|local| local.sidebar_epoch(self.scope.as_str()));
        let Some((local, epoch)) = local.zip(epoch) else {
            return self.overview();
        };
        let threads = match self.sidebar_threads() {
            Ok(threads) => threads,
            Err(error) => return (Err(error.clone()), Err(error)),
        };
        let sessions = local.list_from(threads, Some(epoch)).await;
        let admitted = local.sidebar_epoch(self.scope.as_str()) == Some(epoch);
        let mut names = HashMap::new();
        let threads = sessions
            .into_iter()
            .filter_map(|session| {
                if let Some(name) = session.profile_name {
                    if !admitted {
                        return None;
                    }
                    names.insert(session.summary.id.clone(), name);
                }
                Some(session.summary)
            })
            .collect();
        self.overview_from(Ok(threads), names)
    }

    fn sidebar_threads(&self) -> Result<Vec<nexus_workbench::event::ThreadSummary>, String> {
        Ok(self
            .visible_threads()?
            .into_iter()
            .map(|record| live(record.summary))
            .collect())
    }

    fn overview_from(
        &self,
        threads: Result<Vec<nexus_workbench::event::ThreadSummary>, String>,
        mut names: HashMap<String, String>,
    ) -> (Result<Vec<CodeProject>, String>, Result<Vec<CodeSession>, String>) {
        let threads = match threads {
            Ok(threads) => threads,
            Err(error) => return (Err(error.clone()), Err(error)),
        };
        let (archived, active): (Vec<_>, Vec<_>) = threads.into_iter().partition(|thread| thread.archived);
        let mut row = |thread| {
            let mut session = CodeSession::of(thread);
            session.profile_name = names.remove(&session.id);
            session
        };
        let mut archived: Vec<_> = archived
            .into_iter()
            .filter(|thread| !thread.side_chat)
            .map(&mut row)
            .collect();
        archived.sort_by(list_order);
        let projects = self
            .store()
            .projects()
            .map(|projects| group_rows(projects, active, None, row))
            .map_err(|error| error.to_string());
        (projects, Ok(archived))
    }

    /// The cloud children this computer's sessions started ([`cloud_children::adopt`] files them).
    pub fn cloud_children(&self) -> Vec<nexus_workbench::linked::cloud::CloudChild> {
        self.store().cloud_children().unwrap_or_default()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn projects(&self) -> Result<Vec<CodeProject>, String> {
        self.overview().0
    }

    /// The agent's slash commands, as it last reported them (its `commands` event, carried past any page): None until
    /// it has.
    pub fn commands(&self, thread_id: &str) -> Option<Vec<String>> {
        let page = self.store().events_page(thread_id, None, Some(1)).ok()?;
        page.carried
            .into_iter()
            .chain(page.events)
            .rev()
            .find_map(|stored| match stored.event {
                WbEvent::Commands { commands } => Some(commands),
                _ => None,
            })
    }

    /// The session as the store keeps it and its latest page with the events carried past it: what the Connection pane
    /// reads while the Nexus app runs the sessions (`nexus_workbench::connection_view`).
    pub fn connection_read(
        &self,
        thread_id: &str,
    ) -> Result<
        (
            Option<nexus_workbench::event::ThreadSummary>,
            Vec<nexus_workbench::event::StoredEvent>,
        ),
        String,
    > {
        let page = self
            .store()
            .events_page(thread_id, None, Some(1))
            .map_err(|error| error.to_string())?;
        let summary = self
            .reader
            .thread(thread_id)?
            .filter(|record| {
                record.scope == self.scope.as_str()
                    || (self.include_local && SessionScope::decode(&record.scope).is_local())
            })
            .map(|record| record.summary);
        Ok((summary, page.carried.into_iter().chain(page.events).collect()))
    }

    /// One bounded, metadata-only completion page from the original scoped session, on a worker.
    pub fn completed_turn_page(
        &self,
        thread_id: &str,
        after: i64,
    ) -> Result<Option<nexus_workbench::store::TurnEndPage>, String> {
        let store = self.store();
        if store
            .thread(thread_id)
            .map_err(|error| error.to_string())?
            .is_none_or(|record| record.scope != self.scope.as_str())
        {
            return Ok(None);
        }
        store
            .turn_end_page(thread_id, after)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Whether the session logged an event after number `seq`: an indexed read of at most the new events, so the poll
    /// can skip reading and parsing the transcript when nothing happened.
    pub fn has_events_after(&self, thread_id: &str, seq: i64) -> bool {
        // A read that fails counts as news: the full read then shows why.
        self.store()
            .events_after(thread_id, seq)
            .map_or(true, |events| !events.is_empty())
    }

    /// Agent events for the read-only Workbench, read off the UI thread.
    pub fn agent_events(
        &self,
        id: &str,
        after: i64,
    ) -> Result<
        (
            Vec<nexus_workbench::event::StoredEvent>,
            Option<nexus_workbench::event::ThreadSummary>,
        ),
        String,
    > {
        let (events, summaries) = self.agent_tree_events(id, after)?;
        Ok((events, summaries.into_iter().find(|summary| summary.id == id)))
    }

    /// The crew needs every summary from the same scoped snapshot, without reading child transcripts.
    pub fn agent_tree_events(
        &self,
        id: &str,
        after: i64,
    ) -> Result<
        (
            Vec<nexus_workbench::event::StoredEvent>,
            Vec<nexus_workbench::event::ThreadSummary>,
        ),
        String,
    > {
        let events = self.store().events_after(id, after).map_err(|e| e.to_string())?;
        let scope = self
            .store()
            .scope_of(id)?
            .filter(|scope| self.include_local && SessionScope::decode(scope).is_local());
        let summaries = self
            .store()
            .threads(scope.as_deref().unwrap_or(self.scope.as_str()))?
            .into_iter()
            .map(|record| record.summary)
            .collect();
        Ok((events, summaries))
    }

    /// The session's transcript from event `start` to its end. With no `start`, the latest page; with `older`, the
    /// page before `start` too. A fixed start keeps the blocks above the reader in place as new events arrive.
    pub fn transcript(&self, thread_id: &str, start: Option<i64>, older: bool) -> Result<Transcript, String> {
        let events = match start {
            None => self.reader.events_page(thread_id, None, Some(EVENTS))?.events,
            Some(start) => {
                let from = if older {
                    let page = self.reader.events_page(thread_id, Some(start), Some(EVENTS))?;
                    page.events.first().map_or(start, |event| event.seq)
                } else {
                    start
                };
                self.reader.events_after(thread_id, from - 1)?
            }
        };
        crate::stream::settle(
            &crate::stream::DraftStore::Local,
            thread_id,
            events.iter().map(|stored| &stored.event),
        );
        Ok(Transcript::of(
            events
                .into_iter()
                .map(|stored| (stored.seq, stored.at, stored.event))
                .collect(),
        ))
    }
}

/// Newest attention first, with a stable tie-breaker across store refreshes.
pub fn list_order(a: &CodeSession, b: &CodeSession) -> std::cmp::Ordering {
    b.list_activity().cmp(&a.list_activity()).then_with(|| a.id.cmp(&b.id))
}

/// A project's sessions in the sidebar: pinned first, then the one the person last made or wrote to.
/// What the agent does (a finished turn, an approval, an error) never moves a row. The id breaks a tie.
pub fn place_order(a: &CodeSession, b: &CodeSession) -> std::cmp::Ordering {
    b.pinned
        .cmp(&a.pinned)
        .then_with(|| b.acted_at.cmp(&a.acted_at))
        .then_with(|| a.id.cmp(&b.id))
}

/// The projects in the sidebar: pinned first, then the newest added. Activity never moves one. The id
/// breaks a tie, so this computer's, the servers' and the cloud's projects keep one order however they arrive.
pub fn project_order(a: &CodeProject, b: &CodeProject) -> std::cmp::Ordering {
    b.pinned
        .cmp(&a.pinned)
        .then_with(|| b.added_at.cmp(&a.added_at))
        .then_with(|| a.id.cmp(&b.id))
}

/// An archived project, as the sidebar's "Archived" group lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct ArchivedProject {
    pub id: String,
    pub name: String,
}

/// The archived ones of `projects`, by name (then id, so equal names keep one order).
pub fn archived_projects(projects: Vec<nexus_workbench::event::Project>) -> Vec<ArchivedProject> {
    let mut archived: Vec<ArchivedProject> = projects
        .into_iter()
        .filter(|project| project.archived)
        .map(|project| ArchivedProject {
            id: project.id,
            name: project.name,
        })
        .collect();
    archived.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    archived
}

/// Whether a project at `path` is the empty workspace a session with no project runs in (`wb_project_default`): a
/// folder named `nexus` right in a home folder (`/home/<name>`, `/Users/<name>`, `/root` or `C:\Users\<name>`), on this
/// computer, a server or a cloud machine alike. A repository cloned there (it has a remote) stays a project.
pub fn is_empty_workspace(path: &str, remotes: &[String]) -> bool {
    if !remotes.is_empty() {
        return false;
    }
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    match parts.as_slice() {
        ["root", "nexus"] => true,
        ["home" | "Users", _, "nexus"] => true,
        [drive, users, _, "nexus"] => drive.ends_with(':') && users.eq_ignore_ascii_case("users"),
        _ => false,
    }
}

/// `projects` with their sessions out of `threads`, in [`project_order`] with their sessions in [`place_order`];
/// archived ones left out. `machine`: the server they are on (None: this computer).
pub fn group(
    projects: Vec<nexus_workbench::event::Project>,
    threads: impl IntoIterator<Item = nexus_workbench::event::ThreadSummary>,
    machine: Option<&str>,
) -> Vec<CodeProject> {
    group_rows(projects, threads, machine, CodeSession::of)
}

fn group_rows(
    projects: Vec<nexus_workbench::event::Project>,
    threads: impl IntoIterator<Item = nexus_workbench::event::ThreadSummary>,
    machine: Option<&str>,
    mut row: impl FnMut(nexus_workbench::event::ThreadSummary) -> CodeSession,
) -> Vec<CodeProject> {
    let mut sessions: HashMap<String, Vec<CodeSession>> = HashMap::new();
    let mut sides: HashMap<String, Vec<SideChatActivity>> = HashMap::new();
    for thread in threads {
        if thread.archived {
            continue;
        }
        if thread.side_chat {
            if let Some(parent) = thread.source_thread_id.as_deref() {
                sides
                    .entry(parent.to_string())
                    .or_default()
                    .push(SideChatActivity::of(&thread));
            }
            continue;
        }
        let mut session = row(thread);
        session.machine = machine.map(str::to_string);
        sessions.entry(session.project_id.clone()).or_default().push(session);
    }
    for list in sessions.values_mut() {
        for session in list.iter_mut() {
            session.side_chats = sides.remove(&session.id).unwrap_or_default();
        }
        list.sort_by(place_order);
    }
    let mut projects: Vec<CodeProject> = projects
        .into_iter()
        .filter(|project| !project.archived)
        .map(|project| CodeProject {
            empty_workspace: is_empty_workspace(&project.path, &project.remotes),
            sessions: sessions.remove(&project.id).unwrap_or_default(),
            id: project.id,
            name: project.name,
            branch: project.branch,
            pinned: project.pinned,
            remotes: project.remotes,
            machine: machine.map(str::to_string),
            added_at: project.added_at,
        })
        .collect();
    projects.sort_by(project_order);
    projects
}

/// The blocks a session's events (with their numbers) make: what the person sent, the agent's text and thinking, one
/// line per tool call (marked when its result was an error), each question to use a tool with its answer, and a
/// failed turn's error. Messages still waiting behind the running turn come last, as [`Block::Queued`]; messages taken
/// back are left out, and rewritten ones show their new text.
#[cfg(any(test, feature = "test-support"))]
pub fn blocks(events: impl IntoIterator<Item = (i64, WbEvent)>) -> Vec<Block> {
    blocks_at(events.into_iter().map(|(seq, event)| (seq, 0, event)))
}

/// [`blocks`] from events with their times (ms since 1970): a message shows when it was sent.
pub fn blocks_at(events: impl IntoIterator<Item = (i64, i64, WbEvent)>) -> Vec<Block> {
    read_blocks(events, true).0
}

/// Where an event shows, using its block's first event or the closest earlier event.
pub fn locate(starts: &[i64], seq: i64) -> Option<usize> {
    starts.iter().position(|&start| start == seq).or_else(|| {
        starts
            .iter()
            .enumerate()
            .filter(|(_, start)| **start <= seq)
            .max_by_key(|(_, start)| **start)
            .map(|(index, _)| index)
    })
}

/// Nested blocks and their starting events, kept together when the tree changes reading order.
pub fn blocks_and_starts(events: impl IntoIterator<Item = (i64, i64, WbEvent)>) -> (Vec<Block>, Vec<i64>) {
    let (blocks, starts, _) = read_blocks(events, true);
    (blocks, starts)
}

/// Fold nested blocks, their first events, and the running turn's cost.
fn read_blocks(
    events: impl IntoIterator<Item = (i64, i64, WbEvent)>,
    track_queue: bool,
) -> (Vec<Block>, Vec<i64>, Option<f64>) {
    let mut running = false;
    let mut before: Option<i64> = None;
    let events: Vec<(i64, i64, WbEvent)> = events.into_iter().collect();
    // Before the first switch in this page, its source agent ran the turns.
    let mut agent = events.iter().find_map(|(_, _, event)| match event {
        WbEvent::AgentSwitched { from, .. } => Some(*from),
        _ => None,
    });
    // The sub-agents' status, steps and activity, as the Nexus app's agent tree reads them (`crew_fold`).
    let crew = subagents::crew(&events);
    // Other sessions' messages in the agent inbox, by where each sits (`inbox_fold.rs`).
    let mut inbox = inbox_fold::InboxFold::of(&events);
    // A sub-agent's blocks go under the call that started it (`subagent.rs`).
    let mut blocks: Nest<(i64, Block)> = Nest::default();
    let mut turns: Vec<Slot> = Vec::new();
    // What the running turn spent so far (`timeline.ts`'s turnCost, turnTokens, turnModel).
    let mut spent = (0f64, 0u64, None::<String>);
    let mut tools: HashMap<String, Slot> = HashMap::new();
    let mut setups: HashMap<String, Slot> = HashMap::new();
    let mut approvals: HashMap<String, Slot> = HashMap::new();
    let mut users: HashMap<i64, Slot> = HashMap::new();
    let mut taken_back: Vec<(i64, i64)> = Vec::new();
    let mut queue = Queue::default();
    let mut plan = PlanFold::default();
    let mut account = account_moves::AccountMoves::default();
    let mut turn = 0;
    // The blocks placed when the running turn began: a turn that placed none drew nothing. And whether the person
    // wrote since the last turn ended: the workbench logs their message before the turn it starts.
    let mut turn_from = 0;
    let mut asked = false;
    // The bypass codes whose notice is already shown.
    let mut bypasses: HashSet<String> = HashSet::new();
    let mut turn_notices: HashSet<String> = HashSet::new();
    // The error the last turn ended with, while only notices follow it: an error event with its words joins it.
    let mut turn_error: Option<Slot> = None;
    for (seq, at, event) in events {
        let since = before
            .filter(|before| *before > 0 && at >= *before)
            .map(|before| (at - before) as u64);
        before = Some(at);
        match &event {
            WbEvent::TurnStart { .. } => running = true,
            WbEvent::TurnEnd { .. } => running = false,
            WbEvent::AgentSwitched { to, .. } => {
                agent = Some(*to);
                account.agent_switched();
            }
            _ => {}
        }
        if !matches!(
            event,
            WbEvent::TurnEnd { .. } | WbEvent::Notice { .. } | WbEvent::Error { .. }
        ) {
            turn_error = None;
        }
        // A message sent into the turn, or handed the next one, shows where the agent read it, not where it was sent:
        // mid-answer it would read as part of what came before.
        let read_now = match &event {
            WbEvent::Read { seq: read } if queue.sending.iter().any(|message| message.seq == *read) => Some(*read),
            _ => None,
        };
        if track_queue {
            queue.apply(seq, at, &event);
        }
        plan.apply(&event);
        if let Some(read) = read_now {
            move_to_end(&mut blocks, &mut users, read);
        }
        let notice_kind = event.notice_kind();
        match event {
            WbEvent::Setup {
                id,
                command,
                status,
                output,
                exit_code,
                duration_ms,
            } => {
                let index = *setups.entry(id.clone()).or_insert_with(|| {
                    blocks.place(
                        (
                            seq,
                            Block::Setup(Box::new(nexus_workbench::setup_timeline::SetupRow::new(&id))),
                        ),
                        None,
                    )
                });
                if let Some((_, Block::Setup(row))) = blocks.get_mut(index) {
                    row.apply(&command, status, &output, exit_code, duration_ms);
                }
            }
            // A row that carries inbox messages draws nothing: their own blocks show them, here (`inbox_fold.rs`).
            WbEvent::User { inbox_ids, .. } if !inbox_ids.is_empty() => asked = true,
            WbEvent::User { text, from, images, .. } if !text.trim().is_empty() || !images.is_empty() => {
                asked = true;
                let slot = blocks.place(
                    (
                        seq,
                        Block::User {
                            seq,
                            at,
                            text,
                            from,
                            rewound: false,
                            images: images.len(),
                            image_data: images,
                        },
                    ),
                    None,
                );
                users.insert(seq, slot);
            }
            WbEvent::TurnStart { .. } => {
                spent = (0., 0, None);
                turn = seq;
                turn_from = blocks.placed();
                turn_notices.clear();
            }
            WbEvent::Usage {
                model,
                input_tokens,
                output_tokens,
                cost_usd,
                parent,
                ..
            } => {
                spent.0 += cost_usd;
                spent.1 += input_tokens + output_tokens;
                if parent.is_none() {
                    spent.2 = Some(model);
                }
            }
            // What a rewind or a revert takes back: the messages after `after`, before the event itself.
            WbEvent::Rewind { before, .. } => taken_back.push((before - 1, seq)),
            WbEvent::Revert { turn, .. } => taken_back.push((turn, seq)),
            WbEvent::Text { text, parent, .. } if !text.trim().is_empty() => {
                // A sub-agent's text stays under its call, never in the main answer.
                let owner = blocks.owner(parent.as_deref());
                match blocks.last_mut(owner).map(|(_, block)| block) {
                    // Consecutive text from one turn (or one sub-agent) reads as one answer.
                    Some(Block::Text(previous)) => {
                        previous.push_str("\n\n");
                        previous.push_str(&text);
                    }
                    _ => {
                        blocks.place((seq, Block::Text(text)), parent.as_deref());
                    }
                }
            }
            WbEvent::Thinking { text, parent, .. } if !text.trim().is_empty() => {
                blocks.place(
                    (seq, Block::Thinking(text, since.filter(|_| at > 0))),
                    parent.as_deref(),
                );
            }
            WbEvent::Tool {
                id,
                name,
                input,
                parent,
            } => {
                let slot = if subagent::is_agent_tool(&name) {
                    let row = AgentRow::of(&id, &input, crew.node_of_call(&id));
                    blocks.place_call(&id, (seq, Block::Agent(Box::new(row))), parent.as_deref())
                } else {
                    let block = Block::Tool {
                        call_id: id.clone(),
                        summary: summarize(&input),
                        edit: edited_file(&name, &input).map(|path| (seq, path)),
                        name,
                        error: None,
                        images: Vec::new(),
                        call: Box::new(ToolCall {
                            id: id.clone(),
                            input,
                            output: None,
                        }),
                    };
                    blocks.place((seq, block), parent.as_deref())
                };
                tools.insert(id, slot);
            }
            WbEvent::ToolResult {
                id, output, is_error, ..
            } if matches!(
                tools
                    .get(&id)
                    .and_then(|slot| blocks.get_mut(*slot).map(|(_, block)| block)),
                Some(Block::Agent(_))
            ) =>
            {
                if let Some(Block::Agent(row)) = tools
                    .get(&id)
                    .and_then(|slot| blocks.get_mut(*slot).map(|(_, block)| block))
                {
                    row.ended(output, is_error);
                }
            }
            WbEvent::ToolResult {
                id,
                output,
                images,
                is_error,
                truncated,
                parent,
            } => {
                if let Some(Block::Tool {
                    images: shown,
                    call,
                    name,
                    ..
                }) = tools
                    .get(&id)
                    .and_then(|ix| blocks.get_mut(*ix).map(|(_, block)| block))
                {
                    *shown = crate::code_media::tool_images(images);
                    call.output = Some(ToolOutput {
                        handoff: HandedOff::parse(name, &output, is_error),
                        subsession: started_subsession(name, &output, is_error),
                        text: output.clone(),
                        error: is_error,
                        truncated,
                    });
                }
                if is_error
                    && let Some(Block::Tool { error, .. }) = tools
                        .get(&id)
                        .and_then(|ix| blocks.get_mut(*ix).map(|(_, block)| block))
                {
                    // Claude Code wraps its own refusals in a tag the person need not read.
                    let output = output.trim();
                    let output = output
                        .strip_prefix("<tool_use_error>")
                        .and_then(|inner| inner.strip_suffix("</tool_use_error>"))
                        .unwrap_or(output);
                    *error = Some(output.trim().chars().take(2000).collect());
                }
                if !is_error {
                    let tool = match tools.get(&id).and_then(|ix| blocks.get_mut(*ix)) {
                        Some((_, Block::Tool { name, .. })) => name.clone(),
                        _ => String::new(),
                    };
                    if let Some(page) = page_links::page_in_result(&tool, &output) {
                        blocks.place(
                            (
                                seq,
                                Block::Page {
                                    page_id: page.page_id,
                                    title: page.label,
                                    turn,
                                    seq,
                                    written: true,
                                },
                            ),
                            parent.as_deref(),
                        );
                    }
                }
            }
            WbEvent::TurnEnd {
                status,
                cost_usd,
                duration_ms,
                error,
                ..
            } => {
                let cost_usd = cost_usd.or((spent.0 > 0.).then_some(spent.0));
                let error = error.filter(|error| !error.trim().is_empty());
                // A turn no message of the person's started, that drew nothing and completed, has no footer: Claude
                // Code answers a sub-agent's late notice with an empty result, which the workbench logs as a turn of
                // its own (`Workbench::handle`, "A result with no turn open"). Its footer would be a second mark under
                // the answer before it. What it spent (the sub-agent's late usage) goes to that answer's footer. The
                // person's own turn always keeps its footer, with Restore and Fork, and so does a stopped or failed
                // one, which says so.
                let quiet = !std::mem::take(&mut asked)
                    && blocks.placed() == turn_from
                    && status == TurnStatus::Completed
                    && error.is_none();
                let spent_any = cost_usd.is_some_and(|cost| cost > 0.) || spent.1 > 0;
                let before = turns.last().copied();
                if quiet
                    && spent_any
                    && let Some(Block::Turn {
                        cost_usd: before_cost,
                        tokens: before_tokens,
                        ..
                    }) = before.and_then(|slot| blocks.get_mut(slot)).map(|(_, block)| block)
                {
                    if let Some(cost) = cost_usd.filter(|cost| *cost > 0.) {
                        *before_cost = Some(before_cost.unwrap_or(0.) + cost);
                    }
                    *before_tokens += spent.1;
                    spent.2 = None;
                } else if !quiet || spent_any {
                    let turn = Block::Turn {
                        seq,
                        at,
                        status,
                        duration_ms,
                        cost_usd,
                        tokens: spent.1,
                        model: spent.2.take(),
                        agent,
                        reverted: false,
                    };
                    turns.push(blocks.place((seq, turn), None));
                }
                turn_error = error
                    .filter(|error| !turn_notices.contains(error.trim()))
                    .map(|error| blocks.place((seq, Block::Error(error, None)), None));
                turn_notices.clear();
            }
            // An agent that failed (`Workbench::finish`: it could not start, or it stopped) says why, with what it
            // printed. A launch that failed ends its turn with the same words first (`Workbench::start`'s `fail`): the
            // error shows once, with the detail under it.
            WbEvent::Error { text, detail } if !text.trim().is_empty() => {
                let detail = detail.filter(|detail| !detail.trim().is_empty());
                match turn_error
                    .take()
                    .and_then(|slot| blocks.get_mut(slot))
                    .map(|(_, block)| block)
                {
                    Some(Block::Error(said, shown)) if said.trim() == text.trim() => {
                        if shown.is_none() {
                            *shown = detail;
                        }
                    }
                    _ => {
                        blocks.place((seq, Block::Error(text, detail)), None);
                    }
                }
            }
            WbEvent::Notice { .. } if notice_kind == Some(NoticeKind::Omitted) => {
                // The missing event could have separated two distinct errors.
                turn_error = None;
                turn_notices.clear();
                blocks.place((seq, Block::Omitted), None);
            }
            WbEvent::Approval {
                request_id,
                tool,
                input,
                description,
                suggestions,
                ..
            } => {
                let approval = Block::Approval {
                    request_id: request_id.clone(),
                    summary: summarize(&input),
                    tool,
                    description: description.filter(|text| !text.trim().is_empty()),
                    input,
                    suggestions,
                    answer: None,
                    moved: false,
                    message: None,
                };
                approvals.insert(request_id, blocks.place((seq, approval), None));
            }
            WbEvent::ApprovalResolved {
                request_id,
                decision,
                message,
            } => {
                if let Some(Block::Approval {
                    answer,
                    moved,
                    message: said,
                    ..
                }) = approvals
                    .get(&request_id)
                    .and_then(|slot| blocks.get_mut(*slot).map(|(_, block)| block))
                {
                    *answer = Some(decision);
                    *moved = message.as_deref() == Some(MOVED_ON);
                    *said = message;
                }
            }
            // A command the agent ran outside the shared terminal: the first notice of each code says why, and the
            // repeats are left out. An agent with its own shell bypasses on every command, which would bury the
            // conversation. The Terminal tab lists each command with its reason, but not under the background service.
            WbEvent::Notice { text, .. }
                if text
                    .strip_prefix(nexus_workbench::terminal::BYPASS_NOTICE)
                    .and_then(|rest| rest.split_once(')'))
                    .is_some_and(|(code, _)| !bypasses.insert(code.to_string())) => {}
            WbEvent::Notice { text, .. } if !text.trim().is_empty() => {
                turn_notices.insert(text.trim().to_owned());
                // A watched command's end reads as its step, not as the sentence the agent got.
                let block = match notice_kind {
                    Some(NoticeKind::Watch(watch)) => Block::Watched(Box::new(watch)),
                    _ => Block::Notice(text.clone()),
                };
                let slot = blocks.place((seq, block), None);
                account.notice(&text, slot);
            }
            WbEvent::AgentSwitched { text, .. } if !text.trim().is_empty() => {
                blocks.place((seq, Block::Notice(text)), None);
            }
            // A voice call held in the session ended: its card, at its place (`workspace/session_voice.rs`).
            WbEvent::VoiceCall(call) => {
                blocks.place((seq, Block::Voice(Box::new(call.into()))), None);
            }
            // An approved purchase's receipt, at its place (`side/browser/agent/purchase.rs`).
            WbEvent::Receipt(receipt) => {
                blocks.place((seq, Block::Notice(receipt.line())), None);
            }
            WbEvent::Connection { connection } => account.connected(&connection, seq, &mut blocks),
            WbEvent::ModeChanged { agent, mode, .. } => {
                blocks.place((seq, Block::Notice(mode_marker(agent, mode))), None);
            }
            WbEvent::QueueEdit { seq, text } => {
                if let Some(Block::User { text: previous, .. }) = users
                    .get(&seq)
                    .and_then(|slot| blocks.get_mut(*slot).map(|(_, block)| block))
                {
                    *previous = text;
                }
            }
            _ => {}
        }
        for block in inbox.take_at(seq) {
            blocks.place(block, None);
        }
    }
    let undone = |seq: i64| taken_back.iter().any(|&(after, at)| seq > after && seq < at);
    for (seq, slot) in &users {
        if let Some(Block::User { rewound, .. }) = blocks.get_mut(*slot).map(|(_, block)| block) {
            *rewound = undone(*seq);
        }
    }
    for slot in turns {
        if let Some(Block::Turn { seq, reverted, .. }) = blocks.get_mut(slot).map(|(_, block)| block) {
            *reverted = undone(*seq);
        }
    }
    // On its way and not read yet, a message goes last, after the work it was sent during.
    for seq in queue.sending.iter().map(|message| message.seq) {
        move_to_end(&mut blocks, &mut users, seq);
    }
    // Taken back, a message leaves the conversation; still waiting, it moves to the dock.
    let gone: HashSet<Slot> = queue
        .cancelled
        .iter()
        .chain(queue.waiting.iter().map(|(seq, _)| seq))
        .filter_map(|seq| users.get(seq).copied())
        .collect();
    for slot in gone {
        blocks.remove(slot);
    }
    blocks.extend_top(
        queue
            .waiting
            .into_iter()
            .map(|(seq, text)| (seq, Block::Queued { seq, text })),
    );
    blocks.extend_top(plan.visible().map(|plan| (i64::MAX, Block::Plan(plan))));
    blocks.extend_top(inbox.into_pinned());
    let (blocks, starts) = subagents::flatten_at(blocks);
    let (blocks, starts) = place_pages(blocks, starts);
    let (blocks, starts) = mark_model_switches(blocks, starts);
    (blocks, starts, running.then_some(spent.0))
}

/// The transcript's one line where a session's mode changed, in the words its picker used: "Mode: Manual".
pub fn mode_marker(agent: SessionAgent, mode: PermissionMode) -> String {
    format!("Mode: {}", crate::agents::modes::mode_words(agent, mode).0)
}

/// Moves the person's message `seq` to the end of the transcript's top level, where the next block will follow it.
fn move_to_end(blocks: &mut Nest<(i64, Block)>, users: &mut HashMap<i64, Slot>, seq: i64) {
    let Some(slot) = users.get(&seq).copied() else {
        return;
    };
    let Some(entry) = blocks.get_mut(slot).map(|entry| entry.clone()) else {
        return;
    };
    blocks.remove(slot);
    users.insert(seq, blocks.place(entry, None));
}

/// A tool call in one line: the command, file, pattern or address it was given.
/// The file a file tool's input names, as the Nexus app's `fileAuthors` reads it.
fn edited_file(name: &str, input: &Value) -> Option<String> {
    if !nexus_workbench::changes_source::FILE_TOOLS.contains(&name) {
        return None;
    }
    ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|key| input.get(key).and_then(Value::as_str))
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

fn summarize(input: &Value) -> String {
    let line = [
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
    ]
    .iter()
    .find_map(|key| input.get(key).and_then(Value::as_str))
    .unwrap_or("");
    let line = line.lines().next().unwrap_or("").trim();
    let mut short: String = line.chars().take(90).collect();
    if line.chars().count() > 90 {
        short.push('…');
    }
    short
}

/// Where the agent's work in progress ends: the last block drawn, past the person's messages. A message sent into the
/// running turn lands after the call the agent is in, and does not end that call. Nor does another session's message.
pub fn work_tail(blocks: &[Block]) -> Option<usize> {
    blocks.iter().rposition(|block| {
        !matches!(
            block,
            Block::Queued { .. } | Block::Plan(_) | Block::User { .. } | Block::Inbox(_)
        )
    })
}

/// The question the agent waits on, if any: the latest unanswered one.
pub fn pending_approval(blocks: &[Block]) -> Option<&Block> {
    blocks
        .iter()
        .rev()
        .find(|block| matches!(block, Block::Approval { answer: None, .. }))
}

/// What the planning session is told when its plan goes to a new session (`plan.ts`'s `MOVED_ON`); its plan's row
/// then reads "Moved to a new session".
pub const MOVED_ON: &str =
    "The user is implementing this plan in a new session. Do not implement it here. Stop and wait.";

/// A message's time as the Nexus app shows it under the message (Nexus UI's `relativeMessageTime`): "Just now",
/// "5 minutes ago", "1 hour ago", "3 days ago".
pub fn message_time(at_ms: i64, now_ms: i64) -> String {
    let seconds = (now_ms - at_ms).max(0) / 1000;
    if seconds < 60 {
        return "Just now".into();
    }
    let (size, unit) = [
        (31_536_000, "year"),
        (2_592_000, "month"),
        (86_400, "day"),
        (3_600, "hour"),
        (60, "minute"),
    ]
    .into_iter()
    .find(|(size, _)| seconds >= *size)
    .unwrap_or((60, "minute"));
    let count = seconds / size;
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// A message's exact time, for its tooltip (`MessageTime`'s `dateStyle: "full", timeStyle: "short"`):
/// "Friday, November 6, 2026 at 3:04 PM".
pub fn message_time_exact(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%A, %B %-d, %Y at %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

/// How long ago, as the sidebar's mono ages say it: `now`, `5m`, `3h`, `2d`, `4w`.
/// How long ago, as the Nexus app's `shortAgo` (`status.tsx`): "now", "5m", "3h", "6d", then the
/// local date ("Oct 26").
pub fn age(updated_at_ms: i64, now_ms: i64) -> String {
    let minutes = (now_ms - updated_at_ms).max(0) / 60_000;
    match minutes {
        0 => "now".into(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        1440..=10079 => format!("{}d", minutes / 1440),
        _ => chrono::DateTime::from_timestamp_millis(updated_at_ms)
            .map(|at| at.with_timezone(&chrono::Local).format("%b %-d").to_string())
            .unwrap_or_default(),
    }
}

pub use crate::services::clock::now_ms;

pub use crate::models::code_picker::is_default_entry;

/// The model "Default" runs, by name ("Opus 5.5"), as the Nexus app's chip shows it: what the agent's default entry
/// resolves to, else the agent's first model. A resolved id the agent also lists under its own name keeps that name
/// (agy's "gemini-3.8-flash" is "Gemini 3.8 Flash"); [`model_label`] spells Claude's ids only.
pub fn default_model_name(models: &[nexus_workbench::agent_models::Model]) -> Option<String> {
    let resolved = models
        .iter()
        .find(|model| is_default_entry(model))
        .and_then(|model| model.resolved_id.clone());
    match resolved {
        Some(id) if model_label(&id) == id => Some(
            models
                .iter()
                .find(|model| !is_default_entry(model) && model.id == id)
                .map_or(id, |model| model.name.clone()),
        ),
        Some(id) => Some(model_label(&id)),
        None => models
            .iter()
            .find(|model| !is_default_entry(model))
            .map(|model| model.name.clone()),
    }
}

/// A model id as a name (`modelLabel`): "claude-opus-5-5" (or "claude-opus-5-5-20261101") is "Opus 5.5". The rule is
/// shared with the model keys' step (`nexus_workbench::cycle`).
pub fn model_label(id: &str) -> String {
    nexus_workbench::cycle::model_label(id)
}

/// `blocks` with a one-line notice ("Switched to Opus 5.5") after the person's message that opens a turn on another
/// model than the turn before it. The notice takes the message's event, so it keeps its place as the list updates. A
/// turn still running names no model yet, so its notice comes when it ends. Only the top level counts: a sub-agent's
/// own model is not a switch.
fn mark_model_switches(blocks: Vec<Block>, starts: Vec<i64>) -> (Vec<Block>, Vec<i64>) {
    // Each top-level turn's model, as a name, by the index of the message that opens it.
    let mut opened_on: HashMap<usize, String> = HashMap::new();
    let mut opener: Option<usize> = None;
    for (ix, block) in blocks.iter().enumerate() {
        match block {
            Block::User { from: None, .. } => opener = Some(ix),
            Block::Turn { model, .. } => {
                if let (Some(at), Some(model)) = (opener.take(), model.as_deref()) {
                    opened_on.insert(at, model_label(model));
                }
            }
            _ => {}
        }
    }
    let mut marked = Vec::with_capacity(blocks.len());
    let mut marked_starts = Vec::with_capacity(starts.len());
    let mut last: Option<&String> = None;
    for (ix, (block, start)) in blocks.into_iter().zip(starts).enumerate() {
        marked.push(block);
        marked_starts.push(start);
        let Some(model) = opened_on.get(&ix) else {
            continue;
        };
        if last.is_some_and(|last| last != model) {
            marked.push(Block::Notice(format!("Switched to {model}")));
            marked_starts.push(start);
        }
        last = Some(model);
    }
    (marked, marked_starts)
}

/// `blocks` with a card after each answer for the pages it links to, and one card per page in a turn: a later one
/// (a new version, or a link to a page already written) updates the first.
fn place_pages(blocks: Vec<Block>, starts: Vec<i64>) -> (Vec<Block>, Vec<i64>) {
    let mut placed: Vec<Block> = Vec::with_capacity(blocks.len());
    let mut placed_starts = Vec::with_capacity(starts.len());
    let mut cards: HashMap<(Vec<String>, String), usize> = HashMap::new();
    for (block, start) in blocks.into_iter().zip(starts) {
        let (path, block) = match block {
            Block::Inside { path, block } => (path, *block),
            block => (Vec::new(), block),
        };
        match block {
            Block::User { .. } | Block::Turn { .. } => {
                cards.retain(|(owner, _), _| owner != &path);
                placed.push(in_agent(&path, block));
            }
            Block::Page { .. } => place_page(&mut placed, &mut cards, &path, block),
            Block::Text(text) => {
                let linked = page_links::page_links_in(&text);
                placed.push(in_agent(&path, Block::Text(text)));
                for page in linked {
                    let card = Block::Page {
                        page_id: page.page_id,
                        title: page.label,
                        turn: 0,
                        seq: 0,
                        written: false,
                    };
                    place_page(&mut placed, &mut cards, &path, card);
                }
            }
            block => placed.push(in_agent(&path, block)),
        }
        placed_starts.resize(placed.len(), start);
    }
    (placed, placed_starts)
}

fn in_agent(path: &[String], block: Block) -> Block {
    if path.is_empty() {
        block
    } else {
        Block::Inside {
            path: path.to_vec(),
            block: Box::new(block),
        }
    }
}

/// Add the page card `card`, or update the turn's card for the same page.
fn place_page(
    placed: &mut Vec<Block>,
    cards: &mut HashMap<(Vec<String>, String), usize>,
    path: &[String],
    card: Block,
) {
    let Block::Page {
        page_id,
        title,
        turn,
        seq,
        written,
    } = card
    else {
        return;
    };
    let key = (path.to_vec(), page_id.clone());
    let first = cards
        .get(&key)
        .and_then(|ix| placed.get_mut(*ix))
        .map(|block| match block {
            Block::Inside { block, .. } => block.as_mut(),
            block => block,
        });
    let Some(Block::Page {
        title: first_title,
        turn: first_turn,
        seq: first_seq,
        written: first_written,
        ..
    }) = first
    else {
        cards.insert(key, placed.len());
        placed.push(in_agent(
            path,
            Block::Page {
                page_id,
                title,
                turn,
                seq,
                written,
            },
        ));
        return;
    };
    // A call's title is the page's; a link's text only names a page that has none yet.
    if written {
        (*first_turn, *first_seq, *first_written) = (turn, seq, true);
        if title.is_some() {
            *first_title = title;
        }
    } else if first_title.is_none() {
        *first_title = title;
    }
}

#[cfg(test)]
mod notice_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn the_empty_workspace_is_nexus_right_in_a_home_folder_with_no_remote() {
        use super::is_empty_workspace;
        let none: &[String] = &[];
        assert!(is_empty_workspace("/home/ana/nexus", none));
        assert!(is_empty_workspace("/Users/ana/nexus/", none));
        assert!(is_empty_workspace("/root/nexus", none));
        assert!(is_empty_workspace(r"C:\Users\ana\nexus", none));
        assert!(!is_empty_workspace("/home/ana/code/nexus", none));
        assert!(!is_empty_workspace("/home/ana/nexus-desktop", none));
        assert!(!is_empty_workspace("/srv/ana/nexus", none));
        // A repository cloned at ~/nexus stays a project.
        assert!(!is_empty_workspace(
            "/home/ana/nexus",
            &["git@github.com:org/nexus.git".to_string()]
        ));
    }

    #[test]
    fn setup_updates_keep_one_row_before_the_queued_user_message() {
        let setup = |status: &str, output: &str, exit: Option<i32>| {
            serde_json::from_value(serde_json::json!({"kind":"setup","id":"setup_t","command":"npm ci","status":status,"output":output,"exitCode":exit,"durationMs":4200})).unwrap()
        };
        let user = serde_json::from_value(serde_json::json!({"kind":"user","text":"Fix it"})).unwrap();
        let blocks = super::blocks_at(vec![
            (1, 1, setup("running", "", None)),
            (2, 2, user),
            (3, 3, setup("running", "added packages\n", None)),
            (4, 4, setup("failed", "oops\n", Some(1))),
        ]);
        assert_eq!(blocks.len(), 2);
        let super::Block::Setup(row) = &blocks[0] else {
            panic!("setup stays first")
        };
        assert_eq!(row.output, "added packages\noops\n");
        assert_eq!(row.status, nexus_workbench::event::SetupStatus::Failed);
        assert!(matches!(blocks[1], super::Block::User { .. }));
    }

    /// The user messages and agent texts, in the order the transcript shows them.
    fn reading_order(transcript: &super::Transcript) -> Vec<String> {
        transcript
            .blocks
            .iter()
            .filter_map(|block| match block {
                super::Block::User { text, .. } => Some(format!("user:{text}")),
                super::Block::Text(text) => Some(format!("agent:{text}")),
                _ => None,
            })
            .collect()
    }

    fn event(value: serde_json::Value) -> nexus_workbench::event::WbEvent {
        serde_json::from_value(value).expect("the event fixtures follow the wire contract")
    }

    #[test]
    fn a_message_sent_into_the_turn_shows_where_the_agent_read_it() {
        use nexus_workbench::event::WbEvent;
        let mut events = vec![
            (1, 1, event(json!({"kind":"user","text":"start"}))),
            (2, 2, event(json!({"kind":"turnStart","turnId":"t"}))),
            (3, 3, event(json!({"kind":"text","id":"m","text":"working on it"}))),
            (4, 4, event(json!({"kind":"user","text":"use staging"}))),
            (5, 5, WbEvent::QueueSteer { seq: 4 }),
            (
                6,
                6,
                event(json!({"kind":"text","id":"m","text":"still on the last step"})),
            ),
        ];
        // Not read yet: last, after the work it was sent during.
        assert_eq!(
            reading_order(&super::Transcript::of(events.clone())),
            [
                "user:start",
                "agent:working on it",
                "agent:still on the last step",
                "user:use staging"
            ]
        );
        events.push((7, 7, WbEvent::Read { seq: 4 }));
        events.push((
            8,
            8,
            event(json!({"kind":"text","id":"m","text":"switching to staging"})),
        ));
        // Read: where the agent took it in, before what it did with it.
        assert_eq!(
            reading_order(&super::Transcript::of(events)),
            [
                "user:start",
                "agent:working on it",
                "agent:still on the last step",
                "user:use staging",
                "agent:switching to staging"
            ]
        );
    }

    #[test]
    fn a_queued_message_handed_the_next_turn_shows_after_the_turn_before() {
        use nexus_workbench::event::WbEvent;
        let end =
            json!({"kind":"turnEnd","turnId":"t","status":"completed","durationMs":1,"costUsd":null,"error":null});
        let transcript = super::Transcript::of(vec![
            (1, 1, event(json!({"kind":"user","text":"start"}))),
            (2, 2, event(json!({"kind":"turnStart","turnId":"t"}))),
            (3, 3, event(json!({"kind":"text","id":"m","text":"first answer"}))),
            (4, 4, event(json!({"kind":"user","text":"then the changelog"}))),
            (5, 5, event(json!({"kind":"text","id":"m","text":"first answer, more"}))),
            (6, 6, event(end)),
            (7, 7, event(json!({"kind":"turnStart","turnId":"u"}))),
            (8, 8, WbEvent::Read { seq: 4 }),
            (9, 9, event(json!({"kind":"text","id":"m","text":"changelog done"}))),
        ]);
        assert_eq!(
            reading_order(&transcript),
            [
                "user:start",
                "agent:first answer",
                "agent:first answer, more",
                "user:then the changelog",
                "agent:changelog done"
            ]
        );
    }

    #[test]
    fn image_only_queued_messages_remain_visible_after_the_agent_reads_them() {
        let user: nexus_workbench::event::WbEvent =
            serde_json::from_value(serde_json::json!({"kind":"user","text":"start"})).unwrap();
        let image: nexus_workbench::event::WbEvent = serde_json::from_value(
            serde_json::json!({"kind":"user","text":"","images":[{"mediaType":"image/png","data":"","name":null}]}),
        )
        .unwrap();
        let transcript = super::Transcript::of(vec![
            (1, 1, user),
            (2, 2, image),
            (3, 3, nexus_workbench::event::WbEvent::QueueSteer { seq: 2 }),
            (4, 4, nexus_workbench::event::WbEvent::Read { seq: 2 }),
        ]);
        assert!(
            transcript
                .blocks
                .iter()
                .any(|block| matches!(block, super::Block::User { seq: 2, images: 1, .. }))
        );
        assert_eq!(
            transcript.queue.delivery[&2],
            nexus_workbench::queued_delivery::Delivery::Read { at: 4 }
        );
    }

    #[test]
    fn every_message_the_agent_read_has_its_first_read_time() {
        use nexus_workbench::event::WbEvent;
        let transcript = super::Transcript::of(vec![
            (1, 100, event(json!({"kind":"user","text":"start"}))),
            (2, 200, event(json!({"kind":"turnStart","turnId":"t"}))),
            (3, 300, WbEvent::Read { seq: 1 }),
            (4, 400, event(json!({"kind":"user","text":"also this"}))),
            (5, 500, WbEvent::QueueSteer { seq: 4 }),
            (6, 600, event(json!({"kind":"user","text":"not read yet"}))),
            (7, 700, WbEvent::Read { seq: 4 }),
            (8, 800, WbEvent::Read { seq: 4 }),
        ]);
        // A message sent while nothing ran is read too, not only one sent into a turn; a second Read keeps the first time.
        assert_eq!(transcript.reads, BTreeMap::from([(1, 300), (4, 700)]));
        assert!(!transcript.queue.sending.iter().any(|message| message.seq == 4));
    }

    use super::*;
    use serde_json::json;

    fn ordered_thread(
        id: &str,
        project: &str,
        updated: i64,
        listed: Option<i64>,
    ) -> nexus_workbench::event::ThreadSummary {
        serde_json::from_value(json!({
            "id": id, "projectId": project, "title": id, "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "running", "costUsd": 0.0,
            "nexusSessions": [], "contextTokens": null, "contextWindow": null,
            "createdAt": 1, "updatedAt": updated, "listedAt": listed, "archived": false
        }))
        .unwrap()
    }

    fn ordered_project(id: &str) -> nexus_workbench::event::Project {
        serde_json::from_value(json!({ "id": id, "name": id, "path": ".", "branch": null, "addedAt": 1 })).unwrap()
    }

    #[test]
    fn archived_projects_leave_the_list_and_wait_in_the_archive_by_name() {
        let project = |id: &str, name: &str, archived: bool| -> nexus_workbench::event::Project {
            serde_json::from_value(
                json!({ "id": id, "name": name, "path": ".", "branch": null, "addedAt": 1, "archived": archived }),
            )
            .unwrap()
        };
        let projects = || {
            vec![
                project("p1", "web", true),
                project("p2", "api", false),
                project("p3", "Docs", true),
            ]
        };
        let listed: Vec<String> = group(projects(), [], None).into_iter().map(|p| p.id).collect();
        assert_eq!(listed, ["p2"]);
        assert_eq!(
            archived_projects(projects()),
            [
                ArchivedProject {
                    id: "p3".into(),
                    name: "Docs".into()
                },
                ArchivedProject {
                    id: "p1".into(),
                    name: "web".into()
                },
            ]
        );
    }

    fn message(seq: i64) -> Block {
        Block::User {
            seq,
            at: 0,
            text: "hi".into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    fn turn_on(seq: i64, model: Option<&str>) -> Block {
        Block::Turn {
            seq,
            at: 0,
            status: TurnStatus::Completed,
            duration_ms: 0,
            cost_usd: None,
            tokens: 0,
            model: model.map(str::to_string),
            agent: None,
            reverted: false,
        }
    }

    #[test]
    fn a_turn_on_another_model_opens_with_a_switch_notice() {
        let blocks = vec![
            message(1),
            Block::Text("a".into()),
            turn_on(2, Some("claude-sonnet-5-5")),
            message(3),
            Block::Text("b".into()),
            turn_on(4, Some("claude-opus-5-5")),
        ];
        let (blocks, starts) = mark_model_switches(blocks, vec![1, 1, 2, 3, 3, 4]);
        assert_eq!(blocks[4], Block::Notice("Switched to Opus 5.5".into()));
        assert_eq!(starts, vec![1, 1, 2, 3, 3, 3, 4]);
        assert_eq!(
            blocks.iter().filter(|block| matches!(block, Block::Notice(_))).count(),
            1
        );
    }

    #[test]
    fn the_same_model_the_first_turn_and_a_running_turn_mark_nothing() {
        let blocks = vec![
            message(1),
            turn_on(2, Some("claude-opus-5-5")),
            message(3),
            turn_on(4, Some("claude-opus-5-5-20261101")),
            message(5),
            turn_on(6, None),
            message(7),
            Block::Text("still writing".into()),
        ];
        let (marked, _) = mark_model_switches(blocks.clone(), (1..=8).collect());
        assert_eq!(marked, blocks);
    }

    #[test]
    fn page_cards_keep_their_agent_path_and_event_positions() {
        let text = || Block::Text("[Draft](https://gw.example.com/app/acme/pages/pag_1)".into());
        let nested = || in_agent(&["agent".into()], text());
        let (blocks, starts) = place_pages(vec![nested(), nested(), text()], vec![1, 2, 3]);
        assert_eq!(starts, vec![1, 1, 2, 3, 3]);
        assert!(
            matches!(&blocks[1], Block::Inside {path, block} if path == &["agent"] && matches!(block.as_ref(), Block::Page { page_id, .. } if page_id == "pag_1"))
        );
        assert!(matches!(&blocks[4], Block::Page { page_id, .. } if page_id == "pag_1"));
    }

    #[test]
    fn a_side_chat_never_lists_but_its_parent_keeps_its_state() {
        use nexus_workbench::event::ThreadStatus;
        let parent = ordered_thread("parent", "p", 10, Some(10));
        let mut side = ordered_thread("side", "p", 20, Some(20));
        side.side_chat = true;
        side.source_thread_id = Some("parent".into());
        side.status = ThreadStatus::Approval;
        let mut archived = ordered_thread("old-side", "p", 5, Some(5));
        archived.side_chat = true;
        archived.archived = true;
        archived.source_thread_id = Some("parent".into());
        let projects = group(vec![ordered_project("p")], [parent, side, archived], None);
        let sessions = &projects[0].sessions;
        assert_eq!(sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["parent"]);
        assert_eq!(sessions[0].side_chats.len(), 1);
        let kept = sessions[0].side_chat_activity("side").expect("the side chat's state");
        assert_eq!(kept.activity.status, ThreadStatus::Approval);
        assert_eq!(kept.activity.updated_at, 20);
        assert!(sessions[0].side_chat_activity("old-side").is_none());
    }

    fn added_project(id: &str, added_at: i64) -> nexus_workbench::event::Project {
        let mut project = ordered_project(id);
        project.added_at = added_at;
        project
    }

    #[test]
    fn agent_work_never_moves_a_session_but_a_sent_message_and_a_pin_do() {
        use nexus_workbench::event::ThreadStatus;
        let mut a = ordered_thread("a", "p", 20, Some(20));
        a.acted_at = Some(20);
        let mut b = ordered_thread("b", "p", 10, Some(10));
        b.acted_at = Some(10);
        let ids = |a: &nexus_workbench::event::ThreadSummary, b: &nexus_workbench::event::ThreadSummary| {
            group(vec![ordered_project("p")], [a.clone(), b.clone()], None)[0]
                .sessions
                .iter()
                .map(|s| s.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&a, &b), ["a", "b"]);
        // b's agent streams, finishes its turn, asks for approval, fails and is interrupted: b stays where it is.
        for status in [
            ThreadStatus::Running,
            ThreadStatus::Idle,
            ThreadStatus::Approval,
            ThreadStatus::Error,
            ThreadStatus::Interrupted,
        ] {
            b.status = status;
            b.updated_at += 100;
            b.listed_at = Some(b.updated_at);
            assert_eq!(ids(&a, &b), ["a", "b"], "{status:?} moved it");
        }
        // The person sends b a message: it goes to the top.
        b.acted_at = Some(30);
        assert_eq!(ids(&a, &b), ["b", "a"]);
        // A pin still comes first.
        a.pinned = true;
        assert_eq!(ids(&a, &b), ["a", "b"]);
    }

    #[test]
    fn project_order_ignores_activity_and_keeps_pinned_projects_first() {
        // p has the newer work and the newer message; q was added later.
        let mut a = ordered_thread("a", "p", 999, Some(999));
        a.acted_at = Some(999);
        let b = ordered_thread("b", "q", 5, Some(5));
        let projects = || vec![added_project("p", 1), added_project("q", 2)];
        let ids = |p| {
            group(p, [a.clone(), b.clone()], None)
                .iter()
                .map(|p| p.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(projects()), ["q", "p"]);
        let mut pinned = projects();
        pinned[0].pinned = true;
        assert_eq!(ids(pinned), ["p", "q"]);
    }

    #[test]
    fn an_open_settled_session_stays_settled_and_an_open_snoozed_one_comes_back() {
        let mut session = CodeSession::of(ordered_thread("a", "p", 10, None));
        assert_eq!(session.shown_aside(100, true), None, "an active session");
        session.settled = true;
        assert_eq!(session.shown_aside(100, false), Some(Aside::Settled));
        assert_eq!(
            session.shown_aside(100, true),
            Some(Aside::Settled),
            "open, still settled"
        );
        session.snoozed_until = Some(200);
        assert_eq!(session.shown_aside(100, false), Some(Aside::Snoozed));
        assert_eq!(
            session.shown_aside(100, true),
            None,
            "open, a snoozed one is in its project"
        );
    }

    #[test]
    fn older_hosts_fall_back_to_creation_and_equal_times_have_stable_ids() {
        // No actedAt on the wire: the session was made at 1, whatever its agent did since.
        let a = CodeSession::of(ordered_thread("a", "p", 10, None));
        let b = CodeSession::of(ordered_thread("b", "p", 20, None));
        assert_eq!((a.acted_at, b.acted_at), (1, 1));
        assert_eq!(place_order(&a, &b), std::cmp::Ordering::Less);
        // Recents and the archive still list the latest attention first.
        assert_eq!(a.list_activity(), 10);
        assert_eq!(list_order(&a, &b), std::cmp::Ordering::Greater);
        let mut tied = b.clone();
        tied.activity.listed_at = Some(10);
        assert_eq!(list_order(&a, &tied), std::cmp::Ordering::Less);
        let q = group(vec![ordered_project("q"), ordered_project("p")], [], None);
        assert_eq!(q.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p", "q"]);
    }

    #[test]
    fn a_folder_session_shows_the_latest_pull_request_its_agent_opened() {
        let mut thread = ordered_thread("a", "p", 10, None);
        assert!(thread.worktree.is_none());
        assert_eq!(CodeSession::of(thread.clone()).pull_request, None);
        thread.pull_requests = vec![
            "https://github.com/o/r/pull/1".into(),
            "https://github.com/o/r/pull/2".into(),
        ];
        assert_eq!(
            CodeSession::of(thread).pull_request.as_deref(),
            Some("https://github.com/o/r/pull/2")
        );
    }

    #[test]
    fn a_transcript_keeps_preview_signals_and_main_event_positions_from_one_snapshot() {
        let read = Transcript::of(vec![
            (
                1,
                0,
                WbEvent::User {
                    text: "Start the server".into(),
                    images: Vec::new(),
                    from: None,
                    inbox_ids: vec![],
                },
            ),
            (2, 0, WbEvent::TurnStart { turn_id: "t".into() }),
            (
                3,
                0,
                WbEvent::Tool {
                    id: "server".into(),
                    name: "Bash".into(),
                    input: json!({"command": "npm run dev"}),
                    parent: None,
                },
            ),
            (
                4,
                0,
                WbEvent::ToolResult {
                    id: "server".into(),
                    output: "Local: http://localhost:5173".into(),
                    images: Vec::new(),
                    is_error: false,
                    truncated: false,
                    parent: None,
                },
            ),
            (
                5,
                0,
                WbEvent::TurnEnd {
                    turn_id: "t".into(),
                    status: TurnStatus::Interrupted,
                    cost_usd: None,
                    duration_ms: 1,
                    error: None,
                    cursor: None,
                },
            ),
        ]);
        assert_eq!(
            read.signals,
            [
                Signal::Turn(2),
                Signal::Server {
                    seq: 4,
                    url: "http://localhost:5173/".into()
                },
            ]
        );
        assert_eq!(read.starts, [1, 3, 5]);
        assert_eq!(read.blocks.len(), read.starts.len());
        assert!(read.interrupted);
    }

    #[test]
    fn a_jump_lands_on_the_block_that_holds_its_event() {
        let user = |text: &str| WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let text = |text: &str| WbEvent::Text {
            id: "m".into(),
            text: text.into(),
            parent: None,
        };
        let end = || -> WbEvent {
            serde_json::from_value(json!({
                "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 1, "error": null
            }))
            .unwrap()
        };
        let events = vec![
            (3, 0, user("deploy the gateway")),
            (4, 0, WbEvent::TurnStart { turn_id: "t".into() }),
            (5, 0, text("Deploying.")),
            (6, 0, text("Deployed.")),
            (7, 0, end()),
        ];
        let (blocks, starts) = blocks_and_starts(events);
        assert_eq!(blocks.len(), starts.len());
        assert_eq!(starts, [3, 5, 7]);
        // The message, an answer's first text, and its later text merged into the same block.
        assert_eq!(locate(&starts, 3), Some(0));
        assert_eq!(locate(&starts, 5), Some(1));
        assert_eq!(locate(&starts, 6), Some(1));
        // An event that draws nothing lands on the block before it; none before the first.
        assert_eq!(locate(&starts, 4), Some(0));
        assert_eq!(locate(&starts, 2), None);
    }

    #[test]
    fn empty_turn_after_an_answer_draws_no_second_footer() {
        let end = |status, cost: f64, duration_ms| WbEvent::TurnEnd {
            turn_id: "t".into(),
            status,
            cost_usd: Some(cost),
            duration_ms,
            error: None,
            cursor: None,
        };
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        // Each footer's cost.
        let footers = |events: Vec<WbEvent>| {
            let read = Transcript::of(
                events
                    .into_iter()
                    .enumerate()
                    .map(|(i, event)| (i as i64 + 1, 0, event))
                    .collect(),
            );
            read.blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Turn { cost_usd, .. } => Some(cost_usd.unwrap_or(0.)),
                    _ => None,
                })
                .collect::<Vec<f64>>()
        };
        let answer = || WbEvent::Text {
            id: "m".into(),
            text: "Here's the plan.".into(),
            parent: None,
        };
        // The answer, then the empty result Claude Code sends for a sub-agent's late notice: one footer. When the
        // notice carries the sub-agent's late cost, the answer's footer takes it.
        let answer_then = |late: f64| {
            footers(vec![
                start(),
                answer(),
                end(TurnStatus::Completed, 3.5, 11_351),
                start(),
                end(TurnStatus::Completed, late, 0),
            ])
        };
        assert_eq!(answer_then(0.), vec![3.5]);
        assert_eq!(answer_then(0.25), vec![3.75]);
        // An empty turn with no footer before it keeps its own when it cost something; one that did not complete
        // always does: the footer says so.
        assert_eq!(footers(vec![start(), end(TurnStatus::Completed, 0.2, 900)]), vec![0.2]);
        assert_eq!(footers(vec![start(), end(TurnStatus::Interrupted, 0., 0)]), vec![0.]);
        // A person's message that drew no answer and cost nothing keeps its footer.
        let ask = WbEvent::User {
            text: "go".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        assert_eq!(footers(vec![ask, start(), end(TurnStatus::Completed, 0., 0)]), vec![0.]);
    }

    #[test]
    fn a_transcript_knows_an_interrupt_since_the_message_and_what_still_runs() {
        let end = |status| WbEvent::TurnEnd {
            turn_id: "t".into(),
            status,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        };
        let user = || WbEvent::User {
            text: "go".into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let task = WbEvent::Task {
            task_id: "a1".into(),
            tool_use_id: None,
            task_type: Some("local_agent".into()),
            agent_type: Some("Explore".into()),
            status: nexus_workbench::event::TaskStatus::Running,
            description: "Look around".into(),
            tool_count: None,
            total_tokens: None,
            duration_ms: None,
            detail: None,
        };
        let read = |events: Vec<WbEvent>| {
            Transcript::of(
                events
                    .into_iter()
                    .enumerate()
                    .map(|(i, event)| (i as i64 + 1, 0, event))
                    .collect(),
            )
        };
        let stopped = read(vec![
            user(),
            WbEvent::TurnStart { turn_id: "t".into() },
            task.clone(),
            end(TurnStatus::Interrupted),
        ]);
        assert!(stopped.interrupted);
        assert_eq!((stopped.crew.agents_running, stopped.crew.shells_running), (1, 0));
        let moved_on = read(vec![user(), end(TurnStatus::Interrupted), user()]);
        assert!(!moved_on.interrupted);
        assert!(!read(vec![user(), end(TurnStatus::Completed)]).interrupted);
    }

    #[test]
    fn the_plan_shows_while_open_or_finished_this_turn() {
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        let end = || -> WbEvent {
            serde_json::from_value(json!({
                "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 1, "error": null
            }))
            .unwrap()
        };
        let todo = |statuses: &[&str]| WbEvent::Tool {
            id: "w".into(),
            name: "TodoWrite".into(),
            input: json!({ "todos": statuses.iter().enumerate().map(|(ix, status)| json!({
                "content": format!("step {ix}"), "status": status, "activeForm": format!("doing {ix}")
            })).collect::<Vec<_>>() }),
            parent: None,
        };
        let plan = |events: Vec<WbEvent>| {
            blocks(events.into_iter().enumerate().map(|(ix, event)| (ix as i64, event)))
                .into_iter()
                .find_map(|block| match block {
                    Block::Plan(todos) => Some(todos),
                    _ => None,
                })
        };
        let open = plan(vec![start(), todo(&["completed", "in_progress", "pending"])]).unwrap();
        assert_eq!(open.len(), 3);
        assert_eq!(open[1].status, TodoStatus::InProgress);
        assert_eq!(open[1].active_form.as_deref(), Some("doing 1"));
        // Finished in the running turn: still shown; once that turn ends, hidden.
        assert!(plan(vec![start(), todo(&["completed"])]).is_some());
        assert!(plan(vec![start(), todo(&["completed"]), end()]).is_none());
        assert!(plan(vec![start(), todo(&["completed"]), end(), start()]).is_none());
        // Unfinished, it stays through later turns.
        assert!(plan(vec![start(), todo(&["pending"]), end(), start()]).is_some());
        assert!(plan(vec![start()]).is_none());
    }

    #[test]
    fn a_tools_images_stay_on_its_row_whether_it_failed_or_not() {
        const PIXEL: &str =
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let call = |id: &str| WbEvent::Tool {
            id: id.into(),
            name: "mcp__playwright__browser_take_screenshot".into(),
            input: json!({}),
            parent: None,
        };
        let result = |id: &str, is_error: bool| WbEvent::ToolResult {
            id: id.into(),
            output: "shot".into(),
            images: vec![nexus_workbench::event::Image {
                media_type: "image/png".into(),
                data: PIXEL.into(),
                name: None,
            }],
            is_error,
            truncated: false,
            parent: None,
        };
        let shown = blocks(vec![
            (1, call("a")),
            (2, result("a", false)),
            (3, call("b")),
            (4, result("b", true)),
        ]);
        let images: Vec<_> = shown
            .iter()
            .map(|block| match block {
                Block::Tool { images, error, .. } => (images.len(), error.is_some()),
                _ => panic!("only tool rows"),
            })
            .collect();
        assert_eq!(images, [(1, false), (1, true)]);
        // The call keeps its id, input and result for its opened row.
        let Block::Tool { call, .. } = &shown[1] else {
            panic!("a tool row")
        };
        assert_eq!(call.id, "b");
        assert_eq!(
            call.output.as_ref().map(|output| (output.text.as_str(), output.error)),
            Some(("shot", true))
        );
    }

    #[test]
    fn a_thought_says_how_long_it_took_and_a_running_turn_what_it_cost() {
        let start = WbEvent::TurnStart { turn_id: "t".into() };
        let thought = WbEvent::Thinking {
            id: "h".into(),
            text: "Look in src first.".into(),
            parent: None,
        };
        let usage: WbEvent = serde_json::from_value(json!({
            "kind": "usage", "model": "m", "inputTokens": 10, "outputTokens": 5, "cacheReadTokens": 0,
            "cacheWriteTokens": 0, "costUsd": 0.84
        }))
        .unwrap();
        let end: WbEvent = serde_json::from_value(json!({
            "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 1, "error": null
        }))
        .unwrap();
        let mut events = vec![(1, 1_000, start), (2, 15_200, thought), (3, 15_300, usage)];
        let running = Transcript::of(events.clone());
        assert_eq!(
            running.blocks[0],
            Block::Thinking("Look in src first.".into(), Some(14_200))
        );
        assert_eq!(running.turn_cost, Some(0.84));
        events.push((4, 16_000, end));
        let ended = Transcript::of(events);
        assert_eq!(ended.turn_cost, None);
    }

    #[test]
    fn ages_read_short() {
        let now = 10_000_000_000;
        assert_eq!(age(now, now), "now");
        assert_eq!(age(now - 5 * 60_000, now), "5m");
        assert_eq!(age(now - 3 * 3_600_000, now), "3h");
        assert_eq!(age(now - 2 * 86_400_000, now), "2d");
        // Older than a week: the local date, whose day depends on the time zone.
        assert!(age(now - 30 * 86_400_000, now).contains(char::is_alphabetic));
    }

    fn tool(id: &str, name: &str) -> WbEvent {
        WbEvent::Tool {
            id: id.into(),
            name: name.into(),
            input: json!({}),
            parent: None,
        }
    }

    fn result(id: &str, output: &str, is_error: bool) -> WbEvent {
        WbEvent::ToolResult {
            id: id.into(),
            output: output.into(),
            images: Vec::new(),
            is_error,
            truncated: false,
            parent: None,
        }
    }

    fn answer(text: &str) -> WbEvent {
        WbEvent::Text {
            id: "a".into(),
            text: text.into(),
            parent: None,
        }
    }

    fn wrote(id: &str, title: &str) -> String {
        json!({ "page": { "id": id, "title": title }, "version": { "version": 1 } }).to_string()
    }

    fn card(page_id: &str, title: Option<&str>, turn: i64, seq: i64, written: bool) -> Block {
        Block::Page {
            page_id: page_id.into(),
            title: title.map(str::to_string),
            turn,
            seq,
            written,
        }
    }

    fn cards(blocks: &[Block]) -> Vec<Block> {
        blocks
            .iter()
            .filter(|block| matches!(block, Block::Page { .. }))
            .cloned()
            .collect()
    }

    #[test]
    fn inserted_and_deduplicated_page_cards_keep_later_event_starts_aligned() {
        let user = |text: &str| WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let events = vec![
            (1, 0, user("Make a page")),
            (2, 0, WbEvent::TurnStart { turn_id: "t".into() }),
            (3, 0, answer("[Draft](https://gw.example.com/app/acme/pages/pag_1)")),
            (4, 0, tool("p", "mcp__nexus__createPage")),
            (5, 0, result("p", &wrote("pag_1", "Published"), false)),
            (
                6,
                0,
                WbEvent::TurnEnd {
                    turn_id: "t".into(),
                    status: TurnStatus::Completed,
                    cost_usd: None,
                    duration_ms: 1,
                    error: None,
                    cursor: None,
                },
            ),
            (7, 0, user("Next task")),
        ];
        let (blocks, starts) = blocks_and_starts(events);
        assert_eq!(blocks.len(), starts.len());
        assert_eq!(starts, [1, 3, 3, 4, 6, 7]);
        assert_eq!(cards(&blocks), [card("pag_1", Some("Published"), 2, 5, true)]);
        assert!(matches!(
            blocks[locate(&starts, 6).unwrap()],
            Block::Turn { seq: 6, .. }
        ));
        assert!(matches!(
            blocks[locate(&starts, 7).unwrap()],
            Block::User { seq: 7, .. }
        ));
    }

    #[test]
    fn a_page_a_call_wrote_shows_as_a_card_after_it() {
        let start = WbEvent::TurnStart { turn_id: "t".into() };
        let blocks = blocks(vec![
            (1, start),
            (2, tool("c", "mcp__nexus__createPage")),
            (3, result("c", &wrote("pag_1", "Q3 spend"), false)),
            (4, tool("b", "Bash")),
            (
                5,
                result(
                    "b",
                    "Published.\nView it: https://gw.example.com/app/acme/pages/pag_2\n",
                    false,
                ),
            ),
            // A failed call and another tool's answer write nothing.
            (6, tool("x", "mcp__nexus__createPage")),
            (7, result("x", &wrote("pag_3", "x"), true)),
            (8, tool("y", "mcp__nexus__listTeams")),
            (9, result("y", &wrote("pag_4", "x"), false)),
        ]);
        assert!(matches!(&blocks[0], Block::Tool { name, .. } if name == "mcp__nexus__createPage"));
        assert_eq!(blocks[1], card("pag_1", Some("Q3 spend"), 1, 3, true));
        assert_eq!(blocks[3], card("pag_2", None, 1, 5, true));
        assert_eq!(cards(&blocks).len(), 2);
    }

    #[test]
    fn a_later_version_in_the_turn_updates_the_first_card() {
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        let end = || -> WbEvent {
            serde_json::from_value(json!({
                "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 1, "error": null
            }))
            .unwrap()
        };
        let blocks = blocks(vec![
            (1, start()),
            (2, tool("a", "mcp__nexus__createPage")),
            (3, result("a", &wrote("pag_1", "Draft"), false)),
            (4, tool("b", "mcp__nexus__writePageVersion")),
            (5, result("b", &wrote("pag_1", "Final"), false)),
            (6, end()),
            // The next turn shows its own card.
            (7, start()),
            (8, tool("c", "mcp__nexus__writePageVersion")),
            (9, result("c", &wrote("pag_1", "Final, v3"), false)),
        ]);
        assert_eq!(
            cards(&blocks),
            vec![
                card("pag_1", Some("Final"), 1, 5, true),
                card("pag_1", Some("Final, v3"), 7, 9, true)
            ]
        );
        assert_eq!(blocks[1], card("pag_1", Some("Final"), 1, 5, true));
    }

    /// A compaction, automatic or `/compact`, shows as a divider where it happened, as any notice does. An
    /// empty notice shows nothing.
    #[test]
    fn a_notice_shows_at_its_place_in_the_conversation() {
        let user = |text: &str| WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        let end = || WbEvent::TurnEnd {
            turn_id: "t".into(),
            status: TurnStatus::Completed,
            cost_usd: None,
            duration_ms: 1,
            error: None,
            cursor: None,
        };
        let notice = |text: &str| WbEvent::notice(text);
        let compacted = "Claude Code compacted the conversation to fit its context window.";
        let bypass = format!(
            "{}native_execution_unintercepted): The provider bypassed shared terminal routing; the cause is unknown.",
            nexus_workbench::terminal::BYPASS_NOTICE
        );
        let blocks = blocks(vec![
            (1, user("Refactor the parser")),
            (2, start()),
            (3, answer("Done.")),
            (4, end()),
            (5, notice(compacted)),
            (6, notice("  ")),
            // The first bypass of a code shows; its repeats do not.
            (7, notice(&bypass)),
            (8, notice(&bypass)),
            (9, user("Now add tests")),
            (10, start()),
        ]);
        let at = |found: &dyn Fn(&Block) -> bool| blocks.iter().position(found);
        let answered = at(&|block| matches!(block, Block::Text(text) if text == "Done.")).expect("the answer");
        let divider = at(&|block| block == &Block::Notice(compacted.into())).expect("the notice");
        let next = at(&|block| matches!(block, Block::User { text, .. } if text == "Now add tests"))
            .expect("the next message");
        assert!(answered < divider && divider < next, "{blocks:#?}");
        assert_eq!(
            blocks.iter().filter(|block| matches!(block, Block::Notice(_))).count(),
            2,
            "the compaction and one bypass: {blocks:#?}"
        );
    }

    /// A mode change shows as one divider in the words the composer's picker used, not the shared `text`.
    #[test]
    fn a_mode_change_reads_as_the_picker_named_it() {
        use nexus_workbench::event::PermissionMode;
        let changed = |agent, mode| WbEvent::ModeChanged {
            agent,
            mode,
            text: nexus_workbench::connection_view::mode_notice(mode),
        };
        let blocks = blocks(vec![
            (1, changed(SessionAgent::Claude, PermissionMode::Default)),
            (2, changed(SessionAgent::Claude, PermissionMode::BypassPermissions)),
            (3, changed(SessionAgent::Codex, PermissionMode::Auto)),
        ]);
        assert_eq!(
            blocks,
            vec![
                Block::Notice("Mode: Manual".into()),
                Block::Notice("Mode: Bypass permissions".into()),
                Block::Notice("Mode: Approve for me".into()),
            ]
        );
    }

    /// An agent that exits ends its turn as failed, with no words, then says why (`Workbench::finish`): the reason and
    /// what the agent printed show after the failed turn.
    #[test]
    fn failed_agent_shows_its_reason_and_what_it_printed() {
        let reason = "Antigravity could not start (exit 1).";
        let printed = "bwrap: Can't chdir to /home/ada/src/app: No such file or directory";
        let blocks = blocks(vec![
            (
                1,
                WbEvent::User {
                    text: "Fix the build".into(),
                    images: Vec::new(),
                    from: None,
                    inbox_ids: vec![],
                },
            ),
            (2, WbEvent::TurnStart { turn_id: "t".into() }),
            (
                3,
                WbEvent::TurnEnd {
                    turn_id: "t".into(),
                    status: TurnStatus::Error,
                    cost_usd: None,
                    duration_ms: 0,
                    error: None,
                    cursor: None,
                },
            ),
            (
                4,
                WbEvent::Error {
                    text: reason.into(),
                    detail: Some(printed.into()),
                },
            ),
        ]);
        let failed = blocks
            .iter()
            .position(|block| {
                matches!(
                    block,
                    Block::Turn {
                        status: TurnStatus::Error,
                        ..
                    }
                )
            })
            .expect("the failed turn");
        let error = blocks
            .iter()
            .position(|block| block == &Block::Error(reason.into(), Some(printed.into())))
            .expect("the reason, with what the agent printed");
        assert!(failed < error, "{blocks:#?}");
    }

    /// An error with no detail (a refused sign-in, say) shows its text alone. A blank detail counts as none.
    #[test]
    fn error_without_detail_shows_its_text() {
        let error = |detail: Option<&str>| WbEvent::Error {
            text: "Antigravity is not signed in. Run `agy` to sign in.".into(),
            detail: detail.map(Into::into),
        };
        for detail in [None, Some(" \n ")] {
            assert_eq!(
                blocks(vec![(1, error(detail))]),
                vec![Block::Error(
                    "Antigravity is not signed in. Run `agy` to sign in.".into(),
                    None
                )]
            );
        }
    }

    /// A launch that fails ends its turn with the reason, then records the same reason with what the agent printed
    /// (`Workbench::start`'s `fail`): it shows once, with the detail. The same words show again in a later turn, or
    /// after a message of the person's: only notices may come between a turn's error and the event that joins it.
    #[test]
    fn turn_error_and_error_event_with_the_same_words_show_once() {
        let reason = "Codex could not start: the folder is gone.";
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        let end = || WbEvent::TurnEnd {
            turn_id: "t".into(),
            status: TurnStatus::Error,
            cost_usd: None,
            duration_ms: 0,
            error: Some(reason.into()),
            cursor: None,
        };
        let error = || WbEvent::Error {
            text: reason.into(),
            detail: Some("exit 1".into()),
        };
        let blocks = blocks(vec![
            (1, start()),
            (2, end()),
            (
                3,
                WbEvent::notice("The agent could not start, so it did not read your last message."),
            ),
            (4, error()),
            (5, start()),
            (6, error()),
            (7, end()),
            (
                8,
                WbEvent::User {
                    text: "Try again".into(),
                    images: Vec::new(),
                    from: None,
                    inbox_ids: vec![],
                },
            ),
            (9, error()),
            (10, start()),
            (11, end()),
            (
                12,
                nexus_workbench::event::NoticeKind::Omitted.notice(crate::machines::OMITTED),
            ),
            (13, error()),
        ]);
        let errors: Vec<&Block> = blocks
            .iter()
            .filter(|block| matches!(block, Block::Error(..)))
            .collect();
        let shown = Block::Error(reason.into(), Some("exit 1".into()));
        let alone = Block::Error(reason.into(), None);
        assert_eq!(
            errors,
            vec![&shown, &shown, &alone, &shown, &alone, &shown],
            "{blocks:#?}"
        );
        assert_eq!(blocks[blocks.len() - 2..], [Block::Omitted, shown]);
    }

    #[test]
    fn an_answer_shows_a_card_for_each_page_it_links_to() {
        let start = WbEvent::TurnStart { turn_id: "t".into() };
        let blocks = blocks(vec![
            (1, start),
            (2, tool("a", "mcp__nexus__createPage")),
            (3, result("a", &wrote("pag_1", "Q3 spend"), false)),
            (
                4,
                answer("Done: [the chart](https://gw.example.com/app/acme/pages/pag_1)."),
            ),
            (
                5,
                answer("Also https://gw.example.com/app/acme/pages/pag_2 and https://example.com/"),
            ),
        ]);
        // Consecutive text still reads as one answer; the page the call wrote keeps its one card and its title.
        assert!(matches!(&blocks[2], Block::Text(text) if text.contains("Also")));
        assert_eq!(blocks[3], card("pag_2", None, 0, 0, false));
        assert_eq!(
            cards(&blocks),
            vec![
                card("pag_1", Some("Q3 spend"), 1, 3, true),
                card("pag_2", None, 0, 0, false)
            ]
        );
    }

    #[test]
    fn messages_sent_during_a_turn_wait_in_the_dock() {
        let user = |text: &str| WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        let end: WbEvent = serde_json::from_value(json!({
            "kind": "turnEnd", "turnId": "t", "status": "completed", "costUsd": null, "durationMs": 1, "error": null
        }))
        .unwrap();
        let events = vec![
            (1, user("first")),
            (2, start()),
            (3, user("second")),
            (4, user("third")),
            (5, user("fourth")),
            (6, WbEvent::QueueCancel { seq: 4 }),
            (
                7,
                WbEvent::QueueEdit {
                    seq: 5,
                    text: "fourth, rewritten".into(),
                },
            ),
            (8, end),
            (9, start()),
        ];
        assert_eq!(
            blocks(events),
            // "second" took the next turn: it shows after the turn it waited for, not in the middle of it.
            vec![
                said(1, "first"),
                Block::Turn {
                    seq: 8,
                    at: 0,
                    status: TurnStatus::Completed,
                    duration_ms: 1,
                    cost_usd: None,
                    tokens: 0,
                    model: None,
                    agent: None,
                    reverted: false,
                },
                said(3, "second"),
                Block::Queued {
                    seq: 5,
                    text: "fourth, rewritten".into()
                },
            ]
        );
    }

    fn said(seq: i64, text: &str) -> Block {
        Block::User {
            seq,
            at: 0,
            text: text.into(),
            from: None,
            rewound: false,
            images: 0,
            image_data: Vec::new(),
        }
    }

    #[test]
    fn image_only_user_events_keep_their_source_images() {
        let image = nexus_workbench::event::Image {
            media_type: "image/png".into(),
            data: "aGVsbG8=".into(),
            name: Some("shot.png".into()),
        };
        let blocks = blocks(vec![(
            1,
            WbEvent::User {
                text: String::new(),
                from: None,
                images: vec![image.clone()],
                inbox_ids: vec![],
            },
        )]);
        assert!(
            matches!(&blocks[..], [Block::User { text, images: 1, image_data, .. }] if text.is_empty() && image_data == &vec![image])
        );
    }

    #[test]
    fn a_linked_sessions_message_keeps_its_sender() {
        let from = nexus_workbench::event::Sender::Session {
            thread_id: "t_child".into(),
            title: "Builder".into(),
        };
        let blocks = blocks([(
            3,
            WbEvent::User {
                text: "The work is ready.".into(),
                images: Vec::new(),
                from: Some(from.clone()),
                inbox_ids: vec![],
            },
        )]);
        assert!(matches!(&blocks[..], [Block::User { from: Some(sender), .. }] if *sender == from));
    }

    #[test]
    fn a_rewind_marks_the_messages_it_took_back() {
        let user = |text: &str| WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let events = vec![
            (1, user("first")),
            (2, user("second")),
            (3, user("third")),
            (
                4,
                WbEvent::Rewind {
                    before: 2,
                    cursor: None,
                },
            ),
            (5, user("again")),
        ];
        let rewound: Vec<(i64, bool)> = blocks(events)
            .into_iter()
            .filter_map(|block| match block {
                Block::User { seq, rewound, .. } => Some((seq, rewound)),
                _ => None,
            })
            .collect();
        assert_eq!(rewound, vec![(1, false), (2, true), (3, true), (5, false)]);
    }

    #[test]
    fn turns_end_with_their_line_and_a_revert_marks_the_ones_it_undid() {
        let user = |text: &str| WbEvent::User {
            text: text.into(),
            images: Vec::new(),
            from: None,
            inbox_ids: vec![],
        };
        let start = || WbEvent::TurnStart { turn_id: "t".into() };
        let usage = |model: &str, cost: f64, parent: Option<&str>| WbEvent::Usage {
            model: model.into(),
            input_tokens: 30_000,
            output_tokens: 11_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cache_writes: None,
            cost_usd: cost,
            parent: parent.map(str::to_string),
        };
        let end = |status: &str| -> WbEvent {
            serde_json::from_value(json!({
                "kind": "turnEnd", "turnId": "t", "status": status, "costUsd": null, "durationMs": 2400, "error": null
            }))
            .unwrap()
        };
        let events = vec![
            (1, 1_000, user("first")),
            (2, 1_001, start()),
            (3, 1_002, usage("anthropic/claude-opus-5-5", 0.18, None)),
            (4, 1_003, usage("claude-haiku-5-5", 0.0, Some("task"))),
            (5, 1_004, end("completed")),
            (6, 2_000, user("second")),
            (7, 2_001, start()),
            (8, 2_002, end("interrupted")),
            (9, 3_000, WbEvent::Revert { turn: 5, files: 2 }),
        ];
        let blocks = blocks_at(events);
        type TurnFacts = (i64, TurnStatus, u64, Option<f64>, u64, Option<String>, bool);
        let turns: Vec<TurnFacts> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Turn {
                    seq,
                    at: _,
                    status,
                    duration_ms,
                    cost_usd,
                    tokens,
                    model,
                    reverted,
                    ..
                } => Some((
                    *seq,
                    *status,
                    *duration_ms,
                    *cost_usd,
                    *tokens,
                    model.clone(),
                    *reverted,
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            turns,
            vec![
                (
                    5,
                    TurnStatus::Completed,
                    2400,
                    Some(0.18),
                    82_000,
                    Some("anthropic/claude-opus-5-5".into()),
                    false
                ),
                (8, TurnStatus::Interrupted, 2400, None, 0, None, true),
            ]
        );
        // An answer's time is when its turn ended.
        let ended: Vec<i64> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Turn { at, .. } => Some(*at),
                _ => None,
            })
            .collect();
        assert_eq!(ended, vec![1_004, 2_002]);
        assert!(matches!(
            blocks[0],
            Block::User {
                at: 1_000,
                rewound: false,
                ..
            }
        ));
        assert!(matches!(
            blocks[2],
            Block::User {
                at: 2_000,
                rewound: true,
                ..
            }
        ));
    }

    #[test]
    fn a_plan_moved_to_a_new_session_says_so() {
        let ask = WbEvent::Approval {
            request_id: "r".into(),
            tool_use_id: None,
            tool: "ExitPlanMode".into(),
            input: json!({ "plan": "# Plan" }),
            description: None,
            suggestions: Vec::new(),
            parent: None,
        };
        let moved = |message: Option<&str>| {
            let resolved = WbEvent::ApprovalResolved {
                request_id: "r".into(),
                decision: Decision::Deny,
                message: message.map(str::to_string),
            };
            blocks(vec![(1, ask.clone()), (2, resolved)])
                .into_iter()
                .find_map(|block| match block {
                    Block::Approval { moved, .. } => Some(moved),
                    _ => None,
                })
        };
        assert_eq!(moved(Some(MOVED_ON)), Some(true));
        assert_eq!(moved(Some("not like this")), Some(false));
        assert_eq!(moved(None), Some(false));
    }

    #[test]
    fn message_times_read_as_the_nexus_app_shows_them() {
        let now = 10_000_000_000;
        assert_eq!(message_time(now - 20_000, now), "Just now");
        assert_eq!(message_time(now - 60_000, now), "1 minute ago");
        assert_eq!(message_time(now - 5 * 60_000, now), "5 minutes ago");
        assert_eq!(message_time(now - 3 * 3_600_000, now), "3 hours ago");
        assert_eq!(message_time(now - 86_400_000, now), "1 day ago");
        assert_eq!(message_time(now - 40 * 86_400_000, now), "1 month ago");
        assert_eq!(message_time(now + 5_000, now), "Just now");
        assert!(message_time_exact(now).contains(" at "));
    }

    #[test]
    fn tool_calls_read_as_one_line() {
        assert_eq!(summarize(&json!({ "command": "cargo test\n--all" })), "cargo test");
        assert_eq!(summarize(&json!({ "file_path": "src/main.rs" })), "src/main.rs");
        assert_eq!(summarize(&json!({})), "");
    }

    #[test]
    fn model_labels() {
        assert_eq!(model_label("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_label("claude-haiku-5-5-20261101"), "Haiku 5.5");
        assert_eq!(model_label("gpt-5"), "Gpt 5");
        assert_eq!(model_label("sonnet"), "sonnet");
    }

    #[test]
    fn a_transcript_snapshot_keeps_browser_signals_with_its_page_bounds() {
        let event = serde_json::from_value(json!({
            "kind": "text", "id": "ready", "text": "Local: http://localhost:5173/", "parent": null
        }))
        .unwrap();
        let read = Transcript::of(vec![(700, 0, event)]);
        assert_eq!((read.start, read.last, read.more), (Some(700), 700, true));
        assert_eq!(
            read.signals,
            vec![Signal::Server {
                seq: 700,
                url: "http://localhost:5173/".into()
            }]
        );
        assert_eq!(read.blocks.len(), 1);
    }

    #[test]
    fn a_long_session_opens_at_its_end_reads_older_pages_and_keeps_its_start() {
        let store = CodeStore {
            data: std::path::PathBuf::new(),
            store: Store::in_memory().unwrap(),
            scope: "gateway|org".into(),
            include_local: false,
            sources: source_memo::SourceMemo::off(),
        };
        // A message and its turn's end: a page starts at a message after a finished turn (`page.rs`'s quiet start).
        let turn = |text: String| {
            store
                .store
                .append(
                    "thread",
                    1,
                    &WbEvent::User {
                        text,
                        from: None,
                        images: Vec::new(),
                        inbox_ids: vec![],
                    },
                )
                .unwrap();
            store
                .store
                .append(
                    "thread",
                    1,
                    &WbEvent::TurnEnd {
                        turn_id: "turn".into(),
                        status: TurnStatus::Completed,
                        cost_usd: None,
                        duration_ms: 10,
                        error: None,
                        cursor: None,
                    },
                )
                .unwrap()
        };
        let turns = EVENTS + 25;
        for n in 1..=turns {
            turn(format!("Message {n}"));
        }
        let reader = store.reader();
        let text = |block: &Block| match block {
            Block::User { text, .. } => text.clone(),
            _ => String::new(),
        };

        // It opens at its end: the latest page, with more before it.
        let latest = reader.transcript("thread", None, false).unwrap();
        assert_eq!(latest.blocks.len(), EVENTS);
        assert!(latest.more);
        let start = latest.start.unwrap();
        assert_eq!(text(&latest.blocks[0]), format!("Message {}", (start + 1) / 2));

        // A new turn keeps the start: the blocks above the reader stay where they are.
        let added = turn("New".into());
        let grown = reader.transcript("thread", Some(start), false).unwrap();
        assert_eq!((grown.start, grown.last), (Some(start), added.seq));
        assert_eq!(&grown.blocks[..EVENTS], &latest.blocks[..]);

        // Each older read adds the page before, down to the first message.
        let older = reader.transcript("thread", Some(start), true).unwrap();
        assert!(older.start.unwrap() < start);
        assert!(older.more);
        assert_eq!(
            &older.blocks[older.blocks.len() - grown.blocks.len()..],
            &grown.blocks[..]
        );
        let first = reader.transcript("thread", older.start, true).unwrap();
        assert_eq!(first.start, Some(1));
        assert!(!first.more);
        assert_eq!(first.blocks.len(), (turns + 1) * 2);
        assert_eq!(text(&first.blocks[0]), "Message 1");
    }

    #[test]
    fn reader_runs_off_thread_and_sees_new_writes() {
        let store = CodeStore {
            data: std::path::PathBuf::new(),
            store: Store::in_memory().unwrap(),
            scope: "gateway|org".into(),
            include_local: false,
            sources: source_memo::SourceMemo::off(),
        };
        let append = |text: &str| {
            store
                .store
                .append(
                    "thread",
                    1,
                    &WbEvent::User {
                        text: text.into(),
                        from: None,
                        images: Vec::new(),
                        inbox_ids: vec![],
                    },
                )
                .unwrap()
        };
        let first = append("First message");
        let reader = store.reader();
        let (reader, Transcript { blocks, last: seq, .. }) = std::thread::spawn(move || {
            let read = reader.transcript("thread", None, false).unwrap();
            (reader, read)
        })
        .join()
        .unwrap();
        assert_eq!(seq, first.seq);
        assert!(matches!(&blocks[..], [Block::User { text, .. }] if text == "First message"));
        let second = append("Second message");
        store
            .store
            .append(
                "thread",
                2,
                &WbEvent::Commands {
                    commands: vec!["review".into()],
                },
            )
            .unwrap();
        let end = store
            .store
            .append(
                "thread",
                3,
                &WbEvent::TurnEnd {
                    turn_id: "turn".into(),
                    status: TurnStatus::Interrupted,
                    cost_usd: None,
                    duration_ms: 10,
                    error: None,
                    cursor: None,
                },
            )
            .unwrap();
        std::thread::spawn(move || {
            assert!(reader.has_events_after("thread", seq));
            let (events, summary) = reader.agent_events("thread", seq).unwrap();
            assert_eq!(events.first().unwrap().seq, second.seq);
            assert_eq!(events.last().unwrap().seq, end.seq);
            assert!(summary.is_none());
            let Transcript { blocks, last, .. } = reader.transcript("thread", None, false).unwrap();
            assert_eq!(last, end.seq);
            // The second message was sent during the turn and takes the next one: it shows after the turn's end.
            assert!(matches!(&blocks[..], [Block::User { .. }, Block::Turn { status: TurnStatus::Interrupted, .. }, Block::User { seq, text, .. }] if *seq == second.seq && text == "Second message"));
            assert_eq!(reader.commands("thread"), Some(vec!["review".into()]));
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_side_chat_reader_keeps_the_parent_and_organization_scope() {
        let store = CodeStore {
            data: std::path::PathBuf::new(),
            store: Store::in_memory().unwrap(),
            scope: "gateway|org".into(),
            include_local: false,
            sources: source_memo::SourceMemo::off(),
        };
        let insert = |id: &str, scope: &str, parent: Option<&str>, side_chat: bool| {
            let mut summary = ordered_thread(id, "p", 1, None);
            summary.side_chat = side_chat;
            summary.source_thread_id = parent.map(str::to_owned);
            store
                .store
                .insert_thread(&nexus_workbench::store::ThreadRecord {
                    summary,
                    native_id: format!("native-{id}"),
                    native_started: false,
                    scope: scope.into(),
                    fork_from: None,
                    seed: None,
                    automatic_title: false,
                    delivered_seq: 0,
                    halt: None,
                })
                .unwrap();
        };
        insert("parent", "gateway|org", None, false);
        insert("mine", "gateway|org", Some("parent"), true);
        insert("another-parent", "gateway|org", Some("other"), true);
        insert("another-org", "gateway|other-org", Some("parent"), true);
        insert("ordinary-fork", "gateway|org", Some("parent"), false);
        let reader = store.reader();
        let chats = std::thread::spawn(move || reader.side_chats("parent").unwrap())
            .join()
            .unwrap();
        assert_eq!(chats.into_iter().map(|chat| chat.id).collect::<Vec<_>>(), ["mine"]);
    }

    #[test]
    fn a_summary_is_one_row_of_this_scope_only() {
        let store = CodeStore {
            data: std::path::PathBuf::new(),
            store: Store::in_memory().unwrap(),
            scope: "gateway|org".into(),
            include_local: false,
            sources: source_memo::SourceMemo::off(),
        };
        let insert = |id: &str, scope: &str| {
            let summary = serde_json::from_value(serde_json::json!({
                "id": id, "projectId": "p", "title": "Deploy the docs", "agent": "claude", "model": null,
                "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
                "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false,
            }))
            .unwrap();
            store
                .store
                .insert_thread(&nexus_workbench::store::ThreadRecord {
                    summary,
                    native_id: format!("native-{id}"),
                    native_started: false,
                    scope: scope.into(),
                    fork_from: None,
                    seed: None,
                    automatic_title: false,
                    delivered_seq: 0,
                    halt: None,
                })
                .unwrap();
        };
        insert("mine", "gateway|org");
        insert("theirs", "gateway|other-org");
        assert_eq!(
            store.summary("mine").unwrap().map(|summary| summary.title),
            Some("Deploy the docs".into())
        );
        assert_eq!(store.summary("theirs").unwrap(), None);
        assert_eq!(store.summary("gone").unwrap(), None);
    }

    #[test]
    fn news_is_any_event_after_the_last_one_seen() {
        let store = CodeStore {
            data: std::path::PathBuf::new(),
            store: Store::in_memory().unwrap(),
            scope: "gateway|org".into(),
            include_local: false,
            sources: source_memo::SourceMemo::off(),
        };
        let reader = store.reader();
        let event = || WbEvent::TurnStart { turn_id: "t".into() };
        // A session with nothing stored has nothing after anything.
        assert!(!reader.has_events_after("thread", 0));
        let first = store.store.append("thread", 1, &event()).unwrap();
        assert!(reader.has_events_after("thread", 0));
        assert!(!reader.has_events_after("thread", first.seq));
        let second = store.store.append("thread", 2, &event()).unwrap();
        assert!(reader.has_events_after("thread", first.seq));
        assert!(!reader.has_events_after("thread", second.seq));
        // Another session's events are not this one's.
        assert!(!reader.has_events_after("other", 0));
    }
    #[test]
    fn nested_agent_blocks_keep_event_keys_and_running_turn_cost() {
        let event = |value| serde_json::from_value::<WbEvent>(value).expect("event");
        let transcript = Transcript::of(vec![
            (1, 1, WbEvent::TurnStart { turn_id: "t".into() }),
            (
                2,
                2,
                event(serde_json::json!({ "kind": "tool", "id": "agent", "name": "Task",
                "input": { "description": "Inspect", "prompt": "Inspect" }, "parent": null })),
            ),
            (
                3,
                3,
                event(serde_json::json!({ "kind": "text", "id": "answer", "text": "Main", "parent": null })),
            ),
            (
                4,
                4,
                event(serde_json::json!({ "kind": "text", "id": "nested", "text": "Nested", "parent": "agent" })),
            ),
            (
                5,
                5,
                event(serde_json::json!({ "kind": "usage", "inputTokens": 10,
                "outputTokens": 4, "cacheReadTokens": 0, "cacheWriteTokens": 0, "costUsd": 0.25, "model": "test" })),
            ),
        ]);
        assert_eq!(transcript.turn_cost, Some(0.25));
        let nested = locate(&transcript.starts, 4).expect("nested event");
        let main = locate(&transcript.starts, 3).expect("main event");
        assert!(nested < main, "nested text moves beneath its agent");
        assert_eq!(transcript.blocks[nested].path(), ["agent"]);
        assert!(matches!(transcript.blocks[nested].inner(), Block::Text(text) if text == "Nested"));
        assert!(matches!(transcript.blocks[main], Block::Text(ref text) if text == "Main"));
    }
}

#[cfg(test)]
mod handoff_tests {
    use super::{HandedOff, SessionAgent};
    #[test]
    fn a_handoff_call_names_the_new_session_for_either_agent_and_nothing_else_does() {
        let answer = r#"{"session_id":"t_new","title":"Fix login","agent":"codex","status":"starting"}"#;
        let expected = Some(HandedOff {
            session_id: "t_new".into(),
            title: "Fix login".into(),
            agent: SessionAgent::Codex,
        });
        assert_eq!(
            HandedOff::parse("mcp__nexus_app__handoff_session", answer, false),
            expected
        );
        assert_eq!(HandedOff::parse("handoff_session", answer, false), expected);
        assert_eq!(HandedOff::parse("mcp__nexus_app__start_session", answer, false), None);
        assert_eq!(
            HandedOff::parse("handoff_session", answer, true),
            None,
            "a refusal is a plain row"
        );
        assert_eq!(HandedOff::parse("handoff_session", "not json", false), None);
    }

    #[test]
    fn a_start_names_its_subsession_only_when_a_new_session_was_made() {
        use super::started_subsession;
        let new = r#"{"choice":"new","session_id":"t_child","branch":"nexus/tax-a1b2","status":"starting"}"#;
        let tool = "mcp__nexus_app__start_session";
        assert_eq!(started_subsession(tool, new, false).as_deref(), Some("t_child"));
        assert_eq!(
            started_subsession("start_session", new, false).as_deref(),
            Some("t_child")
        );
        // A wrapper's text around the answer still reads.
        let wrapped = format!("Result:\n{new}\n");
        assert_eq!(started_subsession(tool, &wrapped, false).as_deref(), Some("t_child"));
        let here = r#"{"choice":"here","status":"continue_here","message":"No child session was created."}"#;
        assert_eq!(started_subsession(tool, here, false), None, "Do it here starts nothing");
        assert_eq!(started_subsession(tool, new, true), None, "a refusal keeps its row");
        assert_eq!(started_subsession("mcp__nexus_app__handoff_session", new, false), None);
        assert_eq!(started_subsession(tool, "not json", false), None);
    }

    #[test]
    fn a_cloud_start_reads_its_location_and_a_refusal_its_reason() {
        use super::{CloudStart, ToolCall, ToolOutput, cloud_start};
        use serde_json::json;
        let tool = "mcp__nexus_app__start_session";
        let call = |location: Option<&str>, text: &str, error: bool| ToolCall {
            id: "c1".into(),
            input: match location {
                Some(location) => json!({"prompt": "Run the e2e suite", "location": location}),
                None => json!({"prompt": "Run the e2e suite"}),
            },
            output: Some(ToolOutput {
                text: text.into(),
                error,
                ..ToolOutput::default()
            }),
        };
        let cloud = r#"{"choice":"new","session_id":"cs_1","location":"cloud","status":"starting","next":"wait"}"#;
        let local =
            r#"{"choice":"new","session_id":"t_1","branch":"nexus/e2e","location":"local","status":"starting"}"#;
        assert_eq!(cloud_start(tool, &call(None, cloud, false)), Some(CloudStart::Starting));
        // The person may pick This computer on the card for a cloud request: the answer says where it went.
        assert_eq!(cloud_start(tool, &call(Some("cloud"), local, false)), None);
        let refused = r#"{"code":"fan_out_limit","message":"This session can't start more subsessions."}"#;
        assert_eq!(
            cloud_start(tool, &call(None, refused, true)),
            Some(CloudStart::Refused("This session can't start more subsessions.".into())),
            "Gateway's own code marks a cloud refusal"
        );
        let failed = r#"{"code":"failed","message":"This computer can't start a cloud subsession."}"#;
        assert_eq!(
            cloud_start(tool, &call(Some("cloud"), failed, true)),
            Some(CloudStart::Refused(
                "This computer can't start a cloud subsession.".into()
            ))
        );
        // The agent asked for this computer and the person picked Cloud on the start card: the error names the place.
        let picked = r#"{"code":"failed","message":"Cloud machines are having trouble right now.","location":"cloud"}"#;
        assert_eq!(
            cloud_start(tool, &call(Some("local"), picked, true)),
            Some(CloudStart::Refused(
                "Cloud machines are having trouble right now.".into()
            ))
        );
        assert_eq!(
            cloud_start(tool, &call(Some("local"), failed, true)),
            None,
            "a local refusal keeps its row"
        );
        assert_eq!(
            cloud_start("mcp__nexus_app__handoff_session", &call(None, cloud, false)),
            None
        );
    }
}
