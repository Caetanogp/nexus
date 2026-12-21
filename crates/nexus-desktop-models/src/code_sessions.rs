//! A Code session and its project as the sidebar and the Workbench read them: the data the Code store builds from
//! the workbench's thread summaries (`code.rs`), with no view. The app's `crate::code` re-exports these at their old paths.

use nexus_workbench::event::{Effort, PermissionMode, SessionAgent, ThreadStatus};

#[derive(Debug, Clone, PartialEq)]
pub struct CodeProject {
    pub id: String,
    pub name: String,
    pub branch: Option<String>,
    pub pinned: bool,
    /// The repository's remote URLs, `origin` first: a prompt link names its project by one of them.
    pub remotes: Vec<String>,
    pub sessions: Vec<CodeSession>,
    /// The server it is on (its machine id, `machines.rs`); None on this computer.
    pub machine: Option<String>,
    /// When it was added (ms since 1970): its place in the sidebar, the newest first.
    pub added_at: i64,
    /// The empty workspace (`~/nexus`) a session with no project runs in ([`is_empty_workspace`]). It is not a project
    /// to the person: its sessions are listed with the others in no project (Recent), and no picker offers it.
    pub empty_workspace: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeSession {
    pub id: String,
    /// A linked session's whole summary; None for a session the person started.
    pub linked: Option<std::sync::Arc<nexus_workbench::event::ThreadSummary>>,
    pub title: String,
    /// Its unique name (`nexus_workbench::session_name`), which Claude Code gets as `--name`; None: no name.
    pub name: Option<String>,
    pub status: Status,
    /// Milliseconds since 1970.
    pub updated_at: i64,
    pub created_at: i64,
    /// When the person last made it or sent it a message (`ThreadSummary::acted`): its place in its project.
    pub acted_at: i64,
    pub agent: SessionAgent,
    pub profile_name: Option<String>,
    pub saved_provider: bool,
    /// None: the agent's default model.
    pub model: Option<String>,
    pub mode: PermissionMode,
    pub started_mode: Option<PermissionMode>,
    /// None: the model's default effort.
    pub effort: Option<Effort>,
    /// Fast mode, as saved.
    pub fast: bool,
    /// Pinned from its menu: first in its project.
    pub pinned: bool,
    /// Its worktree's branch, when it has one.
    pub branch: Option<String>,
    /// Snoozed until this time (ms); in the sidebar's "Snoozed" group until then.
    pub snoozed_until: Option<i64>,
    /// A merge of its pull request settled it: in the sidebar's "Settled" group.
    pub settled: bool,
    /// Archived: only in the sidebar's "Archived" group.
    pub archived: bool,
    pub project_id: String,
    /// The latest pull request it opened (in its worktree or its project's folder), or the one it checked out to
    /// review.
    pub pull_request: Option<String>,
    /// A review of someone else's pull request: the app opens no pull request from it.
    pub review: bool,
    /// What it cost so far, as the agent reports it, and how full its context is: the top bar's meter.
    pub cost_usd: f64,
    pub context: Option<(u64, u64)>,
    pub pending: Option<nexus_workbench::event::Pending>,
    pub via: nexus_workbench::event::Via,
    pub account: Option<String>,
    pub connection: Option<Box<nexus_workbench::event::SessionConnection>>,
    pub native_commands: Option<Vec<String>>,
    /// The server it runs on (its machine id, `machines.rs`); None on this computer.
    pub machine: Option<String>,
    /// What its sidebar mark reads: its status and its last completion (`workspace/seen.rs`).
    pub activity: nexus_workbench::attention::Activity,
    /// The person's plan stopped its last turn at a usage limit, and nothing runs: the row over the composer
    /// (`nexus_workbench::limit_stop`).
    pub limited: Option<nexus_workbench::event::LimitStop>,
    /// Its last turn was interrupted (the Continue row over the composer, `nexus_workbench::interrupt`).
    pub interrupted: bool,
    /// Its agent process runs: the summary carries its capabilities, so "Stop all" has a process to end.
    pub live: bool,
    /// The session that started it, as a linked session: the sidebar nests it under that one
    /// (`nexus_workbench::session_tree`).
    pub parent: Option<String>,
    /// The session that handed its work to this one (`handoff_session`): the sidebar says "from a Codex session".
    pub handoff_from: Option<nexus_workbench::event::HandoffFrom>,
    /// Its agent can move a running command to the background (`capabilities.background` holds "shell").
    pub background: bool,
    /// Its agent waits on work past its turn (`nexus_workbench::attention::busy_in_background`).
    pub background_busy: bool,
    /// What its agent left running, what it waits on first; empty from an older host (`ThreadSummary::background`).
    pub background_work: Vec<nexus_workbench::event::BackgroundWork>,
    /// How many things that work is in all, past the list's cap too (`ThreadSummary::background_total`).
    pub background_total: usize,
    /// The linked sessions its agent waits on.
    pub waits_on: Vec<String>,
    /// A wake-up its running agent set for itself (`ThreadSummary::wake`): it goes on by itself then.
    pub wake: Option<nexus_workbench::event::Wake>,
    pub source: Option<String>,
    pub has_worktree: bool,
    pub side_chat: bool,
    /// Its side chats, which the sidebar never lists: what the Workbench's Side chat entry tells
    /// (`workspace/side_chat_status.rs`).
    pub side_chats: Vec<SideChatActivity>,
    pub compact: bool,
    pub orchestration: bool,
    pub at_depth_limit: bool,
    pub agent_started: bool,
    /// What the crew line under the composer reads (`nexus_workbench::crew_chips`).
    pub crew: nexus_workbench::crew_chips::Facts,
    pub start_choices: Vec<nexus_workbench::session_choice::StartChoice>,
    /// Its agent's app actions that wait for the person's answer (`workspace/action_card.rs`).
    pub action_requests: Vec<nexus_workbench::app_actions::ActionRequest>,
}

/// What a side chat's state reads, kept on its parent session.
#[derive(Debug, Clone, PartialEq)]
pub struct SideChatActivity {
    pub id: String,
    pub activity: nexus_workbench::attention::Activity,
    /// The plan stopped its last turn at a usage limit, and nothing runs (`nexus_workbench::limit_stop`).
    pub limited: Option<nexus_workbench::event::LimitStop>,
}

impl SideChatActivity {
    pub fn of(thread: &nexus_workbench::event::ThreadSummary) -> SideChatActivity {
        SideChatActivity {
            id: thread.id.clone(),
            activity: nexus_workbench::attention::Activity::of(thread),
            limited: nexus_workbench::limit_stop::shown(thread.limited, thread.status),
        }
    }
}

impl CodeSession {
    /// Whether it runs on the person's plan subscription, so the app shows the plan's usage, not a dollar cost
    /// ([`nexus_workbench::event::plan_billed`]).
    pub fn plan_billed(&self) -> bool {
        nexus_workbench::event::plan_billed(self.agent, self.via, self.saved_provider)
    }

    /// Its side chat `id`, as the last overview read it.
    pub fn side_chat_activity(&self, id: &str) -> Option<&SideChatActivity> {
        self.side_chats.iter().find(|side| side.id == id)
    }

    /// How many things its agent waits on that the sidebar can name: background work whose end wakes it, and linked
    /// sessions. 0 when only an older host's flag says it works in the background.
    pub fn waiting_count(&self) -> usize {
        let listed = self.background_work.iter().filter(|work| work.waits).count();
        // The list puts this work first: when it fills the list, more of it may be past the cap.
        let work = if listed > 0 && listed == self.background_work.len() {
            self.background_total.max(listed)
        } else {
            listed
        };
        work + self.waits_on.len()
    }

    /// How many commands only run: its agent does not wait on them.
    pub fn kept_count(&self) -> usize {
        let total = self.background_total.max(self.background_work.len());
        total.saturating_sub(self.waiting_count() - self.waits_on.len())
    }

    /// Ordinary streaming activity does not move a row; older hosts fall back to their activity time.
    pub fn list_activity(&self) -> i64 {
        self.activity.listed_at.unwrap_or(self.updated_at)
    }

    pub fn of(thread: nexus_workbench::event::ThreadSummary) -> CodeSession {
        CodeSession {
            saved_provider: thread.provider.is_some(),
            acted_at: thread.acted(),
            source: thread.source_thread_id.clone(),
            has_worktree: thread.worktree.is_some(),
            side_chat: thread.side_chat,
            side_chats: Vec::new(),
            start_choices: thread.start_choices.clone(),
            action_requests: thread.action_requests.clone(),
            compact: thread.capabilities.as_ref().is_some_and(|caps| caps.compact),
            orchestration: thread.orchestration,
            at_depth_limit: thread.at_depth_limit,
            agent_started: thread.capabilities.is_some(),
            linked: thread
                .parent_thread_id
                .is_some()
                .then(|| std::sync::Arc::new(thread.clone())),
            machine: None,
            activity: nexus_workbench::attention::Activity::of(&thread),
            limited: nexus_workbench::limit_stop::shown(thread.limited, thread.status),
            interrupted: thread.status == ThreadStatus::Interrupted,
            live: thread.capabilities.is_some(),
            parent: thread.parent_thread_id.clone(),
            handoff_from: thread.handoff_from.clone(),
            background: thread
                .capabilities
                .as_ref()
                .is_some_and(|capabilities| capabilities.background.iter().any(|kind| kind == "shell")),
            crew: nexus_workbench::crew_chips::Facts::of(&thread),
            background_busy: nexus_workbench::attention::busy_in_background(&thread),
            background_work: thread.background.clone(),
            background_total: thread.background_total as usize,
            waits_on: thread.waits_on.clone(),
            wake: thread.wake.clone(),
            title: if thread.title.trim().is_empty() {
                "New session".into()
            } else {
                thread.title.clone()
            },
            name: thread.name.clone(),
            id: thread.id,
            status: Status::of(thread.status),
            updated_at: thread.updated_at,
            created_at: thread.created_at,
            agent: thread.agent,
            profile_name: None,
            model: thread.model.clone(),
            mode: thread.permission_mode,
            started_mode: thread.started_mode,
            effort: thread.effort,
            fast: thread.fast,
            pinned: thread.pinned,
            branch: thread
                .worktree
                .as_ref()
                .filter(|worktree| !worktree.removed)
                .map(|worktree| worktree.branch.clone()),
            snoozed_until: thread.aside.snoozed_until,
            settled: thread.aside.settled_at.is_some(),
            archived: thread.archived,
            // A review's, else the latest it opened, in its worktree or its project's folder.
            pull_request: match &thread.worktree {
                Some(worktree) => worktree
                    .review
                    .as_ref()
                    .map(|review| review.url.clone())
                    .or_else(|| worktree.pull_request.clone()),
                None => thread.pull_requests.last().cloned(),
            },
            review: thread
                .worktree
                .as_ref()
                .is_some_and(|worktree| worktree.review.is_some()),
            project_id: thread.project_id,
            cost_usd: thread.cost_usd,
            context: thread.context_tokens.zip(thread.context_window),
            pending: thread.pending,
            account: thread.account,
            native_commands: thread.capabilities.as_ref().and_then(|caps| caps.commands.clone()),
            connection: thread.capabilities.and_then(|caps| caps.connection),
            via: thread.via,
        }
    }

    pub fn picker_values(&self) -> nexus_workbench::picker_values::Values {
        nexus_workbench::picker_values::Values::with_pending(
            self.model.as_deref(),
            self.effort,
            self.mode,
            self.pending.as_ref(),
        )
    }

    /// Fast mode as the composer shows it: a change the agent has not answered yet, over the saved one.
    pub fn fast_shown(&self) -> bool {
        self.pending
            .as_ref()
            .and_then(|pending| pending.fast)
            .unwrap_or(self.fast)
    }

    /// Which sidebar group it sits in at `now` (ms), out of its project; None in its project.
    pub fn aside(&self, now: i64) -> Option<Aside> {
        if self.snoozed_until.is_some_and(|until| until > now) {
            Some(Aside::Snoozed)
        } else if self.settled {
            Some(Aside::Settled)
        } else {
            None
        }
    }

    /// The group put aside the sidebar shows this session in, if any, when it is `open` on screen. An open snoozed
    /// session stays in its project while it is on screen; a settled one stays under "Settled", so
    /// opening it does not undo the settle.
    pub fn shown_aside(&self, now: i64, open: bool) -> Option<Aside> {
        match self.aside(now) {
            Some(Aside::Snoozed) if open => None,
            aside => aside,
        }
    }
}

/// The sidebar's groups under the projects, for sessions put aside (`workbench/snooze.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aside {
    Snoozed,
    Settled,
}

impl Aside {
    pub fn label(self) -> &'static str {
        match self {
            Aside::Snoozed => "Snoozed",
            Aside::Settled => "Settled",
        }
    }
}

/// The sidebar's mark for a session (`workbench/sidebar-mark.tsx`): its shape says the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    NeedsYou,
    Failed,
    Idle,
    /// The turn ended, and work its agent started still runs (`nexus_workbench::attention::Mark::Background`).
    Background,
    /// [`Status::Background`], and a reply the person has not read.
    BackgroundUnread,
    /// The turn ended, nothing runs, and its agent set a wake-up (`nexus_workbench::attention::Mark::Scheduled`).
    Scheduled,
    /// [`Status::Scheduled`], and a reply the person has not read.
    ScheduledUnread,
}

impl Status {
    pub fn of(status: ThreadStatus) -> Status {
        match status {
            ThreadStatus::Running | ThreadStatus::Starting => Status::Running,
            ThreadStatus::Approval => Status::NeedsYou,
            ThreadStatus::Error => Status::Failed,
            ThreadStatus::Idle | ThreadStatus::Interrupted => Status::Idle,
        }
    }
}
