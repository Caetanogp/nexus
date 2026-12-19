//! One lease for the machine's work. Every check that asks "may this machine stop now?" reads it: a cloud machine's
//! heartbeat (Gateway sleeps an idle machine), `host_status` (the app replaces an outdated host), the app's update
//! restart, the desktop service's idle exit and the idle reaper. They used to read six different sets of flags, and
//! disagreed: a turn that waited for an approval was idle to the heartbeat, so the machine slept and the approval
//! expired.
//!
//! Each kind of work takes a [`Claim`]: a turn (one that waits for an approval too), a message on its way to an agent,
//! a command left running, a watched command, a sub-agent, a wake-up the agent set, a wait on linked sessions, the
//! machine's own setup, a job in the person's own shells, a keep-awake hold and, on a cloud machine, a scheduled run
//! due soon ([`schedule_claim`]). Some claims end by themselves ([`Claim::until`]): a wake-up past its grace, a hold
//! at its end, a run due soon a little past its time, and on a cloud machine a question to the person after the
//! person's answer wait ([`crate::machine_awake`]). [`Workbench::lease`] reads them all at once. The sessions' part is read under the lock that
//! admits new turns, so [`Workbench::reserve`] can refuse while any claim stands, or close admission until the host
//! stops. A stop that comes anyway (a cloud provider's stop, a signal) ends the turns with the machine's own notice,
//! and the start after it resumes them (`restart_resume`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::awake::{Activity, Hold};
use crate::event::{BackgroundKind, BackgroundWork};
use crate::{Live, LiveState, Workbench, now_ms, wake};

/// The host call that reserves the machine for a stop (`nexus-host`'s server): `{ "for": "update" | "sleep" }`.
pub const RESERVE_CALL: &str = "host_reserve";
/// A host that takes [`RESERVE_CALL`] says so in its hello.
pub const RESERVE_FEATURE: &str = "reserve";
/// How long a reservation keeps new turns out. A stop that never comes (an update that failed) opens them again.
#[cfg(not(test))]
pub const RESERVE_FOR: Duration = Duration::from_secs(2 * 60);
#[cfg(test)]
pub const RESERVE_FOR: Duration = Duration::from_millis(200);

/// How long before a scheduled run is due the machine stays awake for it. Further off, nothing holds it: Gateway
/// sleeps an idle machine and wakes it for the heartbeat's `nextRunAt`. Closer, a sleep would save a few minutes of
/// running time, and the run would wait for a sleep and a wake, each a minute or more. A run more than
/// [`crate::schedules::LATE_MS`] (5 minutes) late counts as missed, so the window is twice that.
pub const SCHEDULE_AHEAD: Duration = Duration::from_secs(10 * 60);
/// How long past its time a due run still holds the machine. The host starts it at its next once-a-minute tick, and
/// from then on its turn holds the machine. Two ticks cover a slow one. A run that never starts (a schedule past its
/// daily limit moves on without one) lets the machine go.
pub const SCHEDULE_LATE: Duration = Duration::from_secs(2 * 60);

/// The claim of a scheduled run due at `at`, read at `now` (epoch ms): from [`SCHEDULE_AHEAD`] before its time until
/// [`SCHEDULE_LATE`] past it. None outside that window.
pub fn schedule_claim(at: i64, now: i64) -> Option<Claim> {
    let ahead = SCHEDULE_AHEAD.as_millis() as i64;
    let until = at.saturating_add(SCHEDULE_LATE.as_millis() as i64);
    (now >= at.saturating_sub(ahead) && now < until).then(|| Claim::new("", Work::Schedule).until(until))
}

/// A kind of work that holds the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Work {
    /// An agent's turn, its start, or a message lined up for its agent.
    Turn,
    /// A turn that waits for the person's answer to an approval. It is work: a stop would expire the approval.
    Approval,
    /// A turn that waits on the linked sessions it started.
    Linked,
    /// Work on its way to an agent with no turn yet: a message being sent, or a cut turn that resumes.
    Starting,
    /// A command left running past its turn: the agent's background shell, or one in the shared terminal.
    Command,
    /// A watched command in the shared terminal: its exit wakes the session's agent.
    Watch,
    /// A sub-agent still running past its parent's turn, or a turn the agent owes.
    Subagent,
    /// A wake-up the agent set, until its grace past its time.
    Wakeup,
    /// The machine sets itself up: the clone and the setup script, with no session open.
    Setup,
    /// Something runs in one of the person's own shells (`wb_shell_*`): a build, a server, a job in the background.
    Shell,
    /// The person or an agent asked to keep the cloud machine awake until a time ([`crate::machine_awake`]).
    KeepAwake,
    /// A scheduled run is due soon ([`schedule_claim`]).
    Schedule,
}

impl Work {
    /// A turn of the session's own agent, at any stage: the idle reaper never stops it.
    pub fn is_turn(self) -> bool {
        matches!(self, Work::Turn | Work::Approval | Work::Linked | Work::Starting)
    }

    /// As the app's keep-awake setting reads it ([`awake::Activity`]). None for a watched command (its command holds
    /// already), the person's own shells, a keep-awake hold and a run due soon: the app's keep-awake never counted them.
    fn activity(self) -> Option<Activity> {
        match self {
            Work::Turn | Work::Approval | Work::Starting | Work::Setup => Some(Activity::Turn),
            Work::Linked => Some(Activity::Linked),
            Work::Command => Some(Activity::Command),
            Work::Subagent => Some(Activity::Subagent),
            Work::Wakeup => Some(Activity::Wakeup),
            Work::Watch | Work::Shell | Work::KeepAwake | Work::Schedule => None,
        }
    }

    /// Whether a host's replacement waits for it. The person's own shells and a keep-awake hold do not hold an update
    /// back, as `host_status` never reported them. Nor does a run due soon: nothing runs yet, so a replacement cuts
    /// nothing, and the new host's first tick starts the run.
    fn holds_an_update(self) -> bool {
        !matches!(self, Work::Shell | Work::KeepAwake | Work::Schedule)
    }
}

/// One piece of work that holds the machine now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Claim {
    /// Its session. Empty for work no session owns: the machine's setup, a message before its session runs.
    pub thread: String,
    pub work: Work,
    /// What it is, for the person: a command's text, a sub-agent's description or a wake-up's reason.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// When it began, epoch milliseconds. None when nobody saw it start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// When it stops holding the machine by itself, epoch milliseconds: a wake-up's time plus its grace, a keep-awake
    /// hold's end, or the end of the person's answer wait for a cloud machine's question. A claim past it stays in the
    /// lease, so its session is still known to work (the idle reaper keeps a question's agent), but the machine may
    /// stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// The agent's own background work while its turn runs: the turn's hold covers it for the app's keep-awake.
    #[serde(skip)]
    folded: bool,
}

impl Claim {
    pub fn new(thread: &str, work: Work) -> Claim {
        Claim {
            thread: thread.to_string(),
            work,
            title: String::new(),
            since: None,
            until: None,
            folded: false,
        }
    }

    /// The same claim, holding the machine only until `until` (epoch ms).
    pub fn until(self, until: i64) -> Claim {
        Claim {
            until: Some(until),
            ..self
        }
    }

    /// Whether it still holds the machine at `now` ([`Claim::until`]).
    fn live(&self, now: i64) -> bool {
        self.until.is_none_or(|until| until > now)
    }

    fn titled(thread: &str, work: Work, title: &str) -> Claim {
        Claim {
            title: title.to_string(),
            ..Claim::new(thread, work)
        }
    }

    fn of_work(thread: &str, work: &BackgroundWork) -> Claim {
        Claim {
            since: work.started_at,
            ..Claim::titled(
                thread,
                match work.kind {
                    BackgroundKind::Shell => Work::Command,
                    BackgroundKind::Agent => Work::Subagent,
                },
                &work.title,
            )
        }
    }

    fn hold(&self) -> Option<Hold> {
        Some(Hold {
            thread: self.thread.clone(),
            session: String::new(),
            activity: self.work.activity()?,
            title: self.title.clone(),
            since: self.since,
            until: self.until,
        })
    }
}

/// The claims on the machine at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lease {
    claims: Vec<Claim>,
    /// When it was read, epoch ms: claims past their [`Claim::until`] hold nothing.
    now: i64,
}

impl Lease {
    /// The claims that hold the machine now.
    pub fn live(&self) -> impl Iterator<Item = &Claim> {
        self.claims.iter().filter(|claim| claim.live(self.now))
    }

    /// Some work holds the machine: it must not stop now.
    pub fn held(&self) -> bool {
        self.live().next().is_some()
    }

    /// Every claim, those past their [`Claim::until`] too.
    pub fn claims(&self) -> &[Claim] {
        &self.claims
    }

    /// Whether session `thread` has a claim of a kind `kind` accepts, past its [`Claim::until`] or not.
    pub fn holds(&self, thread: &str, kind: impl Fn(Work) -> bool) -> bool {
        self.claims
            .iter()
            .any(|claim| claim.thread == thread && kind(claim.work))
    }

    /// Whether work holds the machine against a stop for `why`. A sleep waits for the claims that hold it now
    /// ([`Lease::held`]). An update waits for every claim but the person's shells and a keep-awake hold: it waits for
    /// a question past its answer wait too, since only a sleep lets the person's answer wait run out.
    pub fn held_for(&self, why: Reserve) -> bool {
        match why {
            Reserve::Sleep => self.held(),
            Reserve::Update => self.claims.iter().any(|claim| claim.work.holds_an_update()),
        }
    }

    /// Whether work a host replacement would end holds the machine (`host_status`'s `activeWork`): what
    /// [`Lease::held_for`] an update waits for, past the machine's own setup, which `wb_cloud_setup` reports.
    pub fn held_past_setup(&self) -> bool {
        self.claims
            .iter()
            .any(|claim| claim.work.holds_an_update() && claim.work != Work::Setup)
    }

    /// The claims as the app's keep-awake reads them (`host_status`'s `holds`), without the machine's setup, which
    /// `wb_cloud_setup` reports. An agent's own background work is folded into its running turn.
    pub fn awake_holds(&self) -> Vec<Hold> {
        self.claims
            .iter()
            .filter(|claim| claim.work != Work::Setup && !claim.folded)
            .filter_map(Claim::hold)
            .collect()
    }

    /// Until when a keep-awake hold keeps the machine awake, epoch ms. None when none does.
    pub fn held_until(&self) -> Option<i64> {
        self.live()
            .filter(|claim| claim.work == Work::KeepAwake)
            .filter_map(|claim| claim.until)
            .max()
    }

    /// The sessions whose agent waits for the person's answer, with when each asked (epoch ms), oldest first.
    pub fn asking(&self) -> Vec<(String, i64)> {
        let mut asking: Vec<(String, i64)> = self
            .claims
            .iter()
            .filter(|claim| claim.work == Work::Approval)
            .map(|claim| (claim.thread.clone(), claim.since.unwrap_or(self.now)))
            .collect();
        asking.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
        asking
    }
}

impl Lease {
    /// A lease of `claims`, read at `now`.
    pub fn of(claims: Vec<Claim>, now: i64) -> Lease {
        Lease { claims, now }
    }
}

/// Why the host is to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reserve {
    /// The machine goes to sleep.
    Sleep,
    /// The host is replaced by a newer one.
    Update,
}

impl Reserve {
    /// What a message sent meanwhile is told.
    fn refusal(self) -> &'static str {
        match self {
            Reserve::Sleep => "This machine is going to sleep. Send your message once it is awake again.",
            Reserve::Update => "This machine is updating Nexus. Send your message once it is back.",
        }
    }
}

/// A reservation refused: work still holds the machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Busy(pub Lease);

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut kinds: Vec<String> = Vec::new();
        for claim in self.0.claims() {
            let kind = serde_json::to_value(claim.work)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_default();
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        write!(f, "busy: Work still holds this machine ({}).", kinds.join(", "))
    }
}

/// Work outside the sessions, asked at each read: the machine's own setup, the person's own shells.
pub type Source = Box<dyn Fn() -> Option<Claim> + Send + Sync>;

/// New turns stay out until `until`, for `why`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reserved {
    why: Reserve,
    until: Instant,
}

/// What a lease reads outside the sessions' locks: the shared terminal, the linked sessions' waits and the
/// sources. None of them admits a turn.
pub(crate) struct Outside {
    commands: Vec<(String, BackgroundWork)>,
    watched: HashSet<String>,
    waiting: HashSet<String>,
    claims: Vec<Claim>,
    /// When a cloud machine's next scheduled run is due, epoch ms. Read from the store, which no lease may wait for
    /// under `live`.
    next_run: Option<i64>,
}

/// How a lease reads a session's question to the person: on a cloud machine, it holds the machine only for the
/// person's answer wait ([`crate::machine_awake::Settings::answer_wait`]). None: for as long as it waits.
type AnswerWait = Option<crate::machine_awake::Settings>;

/// The claims of one live session, read under its lock. `waits_on_crew`: its call waits on linked sessions.
fn session_claims(
    id: &str,
    state: &LiveState,
    waits_on_crew: bool,
    now: i64,
    grace: Duration,
    answer: AnswerWait,
) -> Vec<Claim> {
    let mut claims = Vec::new();
    if state.done {
        return claims;
    }
    let turn = if let Some(asked) = state.pending.values().map(|asked| asked.at).min() {
        claims.push(Claim {
            since: Some(asked),
            until: answer.map(|settings| asked.saturating_add(settings.answer_wait().as_millis() as i64)),
            ..Claim::new(id, Work::Approval)
        });
        true
    } else if !state.initialized || !state.turns.is_empty() || !state.unsent.is_empty() || state.steered_notices.holds()
    {
        claims.push(Claim::new(id, if waits_on_crew { Work::Linked } else { Work::Turn }));
        true
    } else {
        false
    };
    // The agent's own background work holds the machine during its turn too: a question to the person may stop
    // holding it ([`Claim::until`]) while the command it started still runs.
    let first = claims.len();
    claims.extend(
        crate::running_work::agent_running(state)
            .iter()
            .map(|work| Claim::of_work(id, work)),
    );
    let listed = claims[first..].iter().any(|claim| claim.work == Work::Subagent);
    // A turn the agent owes is its next turn: it holds only once this one ended.
    if ((state.owed > 0 && !turn) || state.agents_running()) && !listed {
        claims.push(Claim::new(id, Work::Subagent));
    }
    for claim in &mut claims[first..] {
        claim.folded = turn;
    }
    if let Some(pending) = &state.wake
        && wake::may_come(pending.wake.at, now, grace)
    {
        claims.push(Claim {
            since: Some(pending.wake.set_at),
            until: Some(pending.wake.at + grace.as_millis() as i64),
            ..Claim::titled(id, Work::Wakeup, &pending.wake.reason)
        });
    }
    claims
}

/// A live session, with its state if its lock was free.
pub(crate) struct Locked<'a> {
    pub(crate) id: &'a str,
    pub(crate) live: &'a Live,
    /// None: another thread holds it now, so the session is changing.
    pub(crate) state: Option<MutexGuard<'a, LiveState>>,
}

/// Every live session, each state locked if it is free. Never waits: a session can hold its state and wait for the
/// store, while an append takes the store before the registry, so waiting under the registry's lock would close a
/// cycle.
pub(crate) fn try_lock(lives: &HashMap<String, Arc<Live>>) -> Vec<Locked<'_>> {
    lives
        .iter()
        .map(|(id, live)| Locked {
            id,
            live,
            state: match live.state.try_lock() {
                Ok(state) => Some(state),
                Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            },
        })
        .collect()
}

impl Workbench {
    /// Every claim on the machine now, in every organization. A session that is changing at that moment holds the
    /// machine as a turn.
    pub fn lease(&self) -> Lease {
        let outside = self.outside();
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        self.lease_of(&try_lock(&lives), outside)
    }

    /// Reserves the machine for a stop: refused while a claim stands that holds it for `why`
    /// ([`Lease::held_for`]). Granted, it keeps new turns and new messages out for [`RESERVE_FOR`], or until the host
    /// stops. Read and set under the locks that admit them, so no turn starts between the read and the stop.
    pub fn reserve(&self, why: Reserve) -> std::result::Result<(), Busy> {
        let outside = self.outside();
        let lives = self.inner.live.lock().unwrap_or_else(|p| p.into_inner());
        let lease = self.lease_of(&try_lock(&lives), outside);
        if lease.held_for(why) {
            return Err(Busy(lease));
        }
        *self.reserved() = Some(Reserved {
            why,
            until: Instant::now() + RESERVE_FOR,
        });
        Ok(())
    }

    /// Adds work outside the sessions that every lease asks about, such as a host's shells for the person.
    pub fn add_lease_source(&self, source: Source) {
        self.inner
            .lease_sources
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(source);
    }

    /// Why a new turn is refused now: an update restart, or a reservation that has not run out. Read under the `live`
    /// lock or a session's state lock, as [`Workbench::reserve`] sets it under both.
    pub(crate) fn admission_closed(&self) -> Option<&'static str> {
        if self.inner.update_restart.load(std::sync::atomic::Ordering::SeqCst) {
            return Some(UPDATE_RESTART);
        }
        let mut reserved = self.reserved();
        match *reserved {
            Some(Reserved { why, until }) if Instant::now() < until => Some(why.refusal()),
            Some(_) => {
                *reserved = None;
                None
            }
            None => None,
        }
    }

    fn reserved(&self) -> MutexGuard<'_, Option<Reserved>> {
        self.inner.reserved.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Read before the `live` lock is taken: the terminal and the links have locks of their own.
    pub(crate) fn outside(&self) -> Outside {
        let claims = self
            .inner
            .lease_sources
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter_map(|source| source())
            .collect();
        Outside {
            commands: self.terminal_commands(),
            watched: self.inner.terminals.watched_running(&self.config().scope),
            waiting: self.waiting_parents(),
            claims,
            // Only a cloud machine's: Gateway sleeps it. A computer's own sleep is the app's keep-awake setting.
            next_run: self
                .config()
                .machine_awake
                .is_some()
                .then(|| self.next_schedule_at())
                .flatten(),
        }
    }

    /// The lease, from the live sessions locked now and what was read outside them.
    pub(crate) fn lease_of(&self, sessions: &[Locked<'_>], outside: Outside) -> Lease {
        let config = self.config();
        let (now, grace) = (now_ms(), config.wake_timing.grace);
        let awake = config.machine_awake.clone();
        let answer = awake.as_ref().map(|awake| awake.settings());
        let mut claims: Vec<Claim> = sessions
            .iter()
            .flat_map(|session| match &session.state {
                Some(state) => session_claims(
                    session.id,
                    state,
                    outside.waiting.contains(session.id),
                    now,
                    grace,
                    answer,
                ),
                None => vec![Claim::new(session.id, Work::Turn)],
            })
            .collect();
        if let Some(hold) = awake.and_then(|awake| awake.hold(now)) {
            claims.push(Claim {
                until: Some(hold.until),
                ..Claim::titled(&hold.thread, Work::KeepAwake, &hold.reason)
            });
        }
        claims.extend(
            outside
                .commands
                .iter()
                .map(|(thread, work)| Claim::of_work(thread, work)),
        );
        claims.extend(outside.watched.iter().map(|thread| Claim::new(thread, Work::Watch)));
        if self.inner.update_activities.load(std::sync::atomic::Ordering::SeqCst) != 0 {
            claims.push(Claim::titled("", Work::Starting, "Updating"));
        }
        claims.extend(outside.claims);
        claims.extend(outside.next_run.and_then(|at| schedule_claim(at, now)));
        Lease { claims, now }
    }
}

/// What a message sent during an update restart is told.
pub(crate) const UPDATE_RESTART: &str = "Nexus is restarting for an update. Send your message after it opens.";

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;
