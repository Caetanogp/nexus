//! The plan usage probe: the plans of the selected execution host as the usage line under the New session composer
//! reads them, the agents a running reading still waits on, and when to read again.
//!
//! The window holds one `PlanProbe` (field `plan_probe`). `Workspace::probe_plans` (`new_code.rs`) says which host and
//! session it reads for; this struct decides whether a reading is due and keeps what came back. The working tick
//! (`mod.rs`) asks `stale` to know when the composer may show older plans than the plan book has.

use std::time::{Duration, Instant};

use gpui_kit::Task;
use nexus_workbench::event::SessionAgent;
use nexus_workbench::plan_book::PlanBook;
use nexus_workbench::plans::PlanUsage;

use super::usage_warning::UsageWarnings;
use crate::pages::subscriptions::Progress;

/// A host's plans as read, or why the reading failed.
pub(super) type Reading = Result<Vec<PlanUsage>, String>;

/// Plans read less than this long ago are fresh: the Nexus app's 60 s refetch.
const FRESH: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct PlanProbe {
    /// The last reading, and when it came.
    usage: Option<(Instant, Reading)>,
    /// The agents whose logins on this computer the running reading has not read yet.
    waiting: Vec<SessionAgent>,
    task: Option<Task<()>>,
    /// The execution host the plans are read on; None for this computer.
    host: Option<String>,
    /// Whether the last probe permitted live checks for visible usage.
    live_visible: bool,
    /// When the selected Antigravity session last changed, by its host's clock, as the last reading started; None
    /// when none was selected or its turn ran then.
    turn: Option<i64>,
    /// The plan book's `changes` the composer's plans last showed (`plan_book.rs`).
    book_seen: u64,
    /// A server's plans as known: its readings, newest per limit (`nexus_workbench::plan_book`).
    remote_book: PlanBook,
    /// The usage warnings over the composer that the person dismissed (`usage_warning.rs`).
    pub(super) warnings: UsageWarnings,
    /// Whether this computer saved the Claude sign-in it puts on cloud machines (`Cloud::account`), as last read.
    /// A cloud session's local plan reading counts on it (`plan_host::reading_here_is_ours`).
    cloud_claude: bool,
    /// Tests: the machines whose hosts answer `wb_plans`.
    #[cfg(test)]
    answering: Vec<String>,
}

impl PlanProbe {
    /// The last reading, or None while none came.
    pub(super) fn reading(&self) -> Option<&Reading> {
        self.usage.as_ref().map(|(_, reading)| reading)
    }

    /// The plans of the last reading, when it worked.
    pub(super) fn plans(&self) -> Option<&[PlanUsage]> {
        match self.reading() {
            Some(Ok(plans)) => Some(plans),
            _ => None,
        }
    }

    /// The plans of the last reading, to change in place (an account picked before its save).
    pub(super) fn plans_mut(&mut self) -> Option<&mut Vec<PlanUsage>> {
        match &mut self.usage {
            Some((_, Ok(plans))) => Some(plans),
            _ => None,
        }
    }

    /// The agents the running reading has not read yet.
    pub(super) fn waiting(&self) -> &[SessionAgent] {
        &self.waiting
    }

    /// Forget the last reading, so the next probe reads again.
    pub(super) fn forget(&mut self) {
        self.usage = None;
        self.cloud_claude = false;
    }

    /// Whether this computer saved the Claude sign-in it puts on cloud machines, as last read.
    pub(super) fn cloud_claude(&self) -> bool {
        self.cloud_claude
    }

    /// The cloud machines' account answered: whether this computer saved their Claude sign-in.
    pub(super) fn set_cloud_claude(&mut self, saved: bool) {
        self.cloud_claude = saved;
    }

    /// The plans on screen may be old: the last reading passed a minute, or the plan book learned something since.
    pub(super) fn stale(&self, book_changes: u64) -> bool {
        self.usage
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() >= FRESH || book_changes != self.book_seen)
    }

    /// Read on `host` from now on. Another host drops what was read and the reading that runs.
    pub(super) fn follow(&mut self, host: &Option<String>) {
        if &self.host != host {
            *self = PlanProbe {
                host: host.clone(),
                book_seen: self.book_seen,
                turn: self.turn,
                warnings: std::mem::take(&mut self.warnings),
                cloud_claude: self.cloud_claude,
                #[cfg(test)]
                answering: std::mem::take(&mut self.answering),
                ..Default::default()
            };
        }
    }

    /// This computer's plans show the plan book's news: a session's report, or Settings' newer reading.
    pub(super) fn see_book(&mut self, changes: u64, shown: impl FnOnce(&[PlanUsage]) -> Vec<PlanUsage>) {
        if self.book_seen != changes {
            self.book_seen = changes;
            if self.host.is_none()
                && let Some((_, Ok(plans))) = &mut self.usage
            {
                *plans = shown(plans);
            }
        }
    }

    /// Whether a reading starts now. `idle_antigravity` is when the selected idle Antigravity session last changed;
    /// `live` is whether the composer shows a plan read on demand. A reading that starts records both.
    pub(super) fn due(&mut self, idle_antigravity: Option<i64>, live: bool) -> bool {
        // agy reports no limits during a turn: an Antigravity session's limits are read again once it changed after the
        // last reading started with its turn over. Both times are its host's, so this computer's clock never meets them.
        let turn_ended = idle_antigravity.is_some_and(|at| self.turn.is_none_or(|read| at > read));
        let live_became_visible = live && !self.live_visible;
        if !live {
            self.live_visible = false;
        }
        let fresh = self
            .usage
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < FRESH && !turn_ended);
        // Tests never read the real plans: `off_thread` starts an OS thread the test scheduler cannot follow, and its
        // answer would wake a test task from outside, after the test, and abort the whole run.
        if (fresh && !live_became_visible) || self.task.is_some() || cfg!(test) {
            return false;
        }
        self.turn = idle_antigravity;
        self.live_visible = live;
        true
    }

    /// The reading that runs; dropping it stops it.
    pub(super) fn run(&mut self, task: Task<()>) {
        self.task = Some(task);
    }

    /// This computer's reading answered for some agents: their plans show over the last ones, and the others wait.
    pub(super) fn progress(&mut self, read: &Progress) {
        let before = self.plans().unwrap_or(&[]);
        crate::plan_book::learn(read.fresh());
        let plans = crate::plan_book::shown(&read.over(before));
        self.waiting = read.waiting();
        self.usage = Some((Instant::now(), Ok(plans)));
    }

    /// The reading ended. An older or limitless reading does not replace newer limits (`plan_book`). A server's plans
    /// are its own.
    pub(super) fn finish(&mut self, plans: Reading) {
        let local = self.host.is_none();
        let plans = plans.map(|plans| {
            if local {
                crate::plan_book::read(&plans)
            } else {
                self.remote_book.read(&plans);
                self.remote_book.shown(&plans)
            }
        });
        self.usage = Some((Instant::now(), plans));
        self.waiting.clear();
        self.task = None;
    }

    /// Tests: the plans as read just now.
    #[cfg(test)]
    pub(super) fn set_reading(&mut self, reading: Option<Reading>) {
        self.usage = reading.map(|reading| (Instant::now(), reading));
    }

    /// Tests: no agent waits.
    #[cfg(test)]
    pub(super) fn clear_waiting(&mut self) {
        self.waiting.clear();
    }

    /// The machine the plans are read on; None for this computer.
    pub(super) fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    /// Tests: machine `id`'s host answers `wb_plans`, as a connected host whose hello names the feature does.
    #[cfg(test)]
    pub(super) fn answer_in_test(&mut self, id: &str) {
        self.answering.push(id.to_string());
    }

    #[cfg(test)]
    pub(super) fn answers_in_test(&self, id: &str) -> bool {
        self.answering.iter().any(|answering| answering == id)
    }
}

#[cfg(test)]
#[path = "plan_probe_trigger_tests.rs"]
mod trigger_tests;
