//! Settings › Keep awake applied to the holds the worker reads: the activity scope first, then the longest-hold
//! limits, then Let it sleep. A limit never stops the work: that work only stops holding the computer.

use std::collections::{HashMap, HashSet};

use nexus_desktop_core::keep_awake::{KeepAwake, SessionAwake};
use nexus_workbench::awake::{Activity, Hold};

/// The sessions with their own choice, by session id (`Settings::keep_awake_sessions`).
pub type Sessions = std::collections::BTreeMap<String, SessionAwake>;

/// A session's hold clock resets once it held nothing for this long.
const SESSION_BREAK_MS: i64 = 5 * 60_000;

/// A hold read now, and whether it came from a remote machine.
pub(crate) struct Read {
    pub hold: Hold,
    pub remote: bool,
}

/// A hold that keeps the computer awake now, and when it stops by itself: a wake-up's grace or a limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub hold: Hold,
    pub ends_at: Option<i64>,
}

/// What the gate remembers between reads: when it first saw each hold and each session hold, and what the person let
/// sleep.
#[derive(Default)]
pub(crate) struct Gate {
    first_seen: HashMap<String, i64>,
    /// Per session: since when it holds, and when it last held.
    sessions: HashMap<String, (i64, i64)>,
    /// Since when anything holds, and whether All work together ran out (until nothing holds).
    total: Option<(i64, bool)>,
    /// The holds Let it sleep released: they hold no more while they last.
    slept: HashSet<String>,
}

fn minutes(value: u32) -> Option<i64> {
    (value > 0).then(|| i64::from(value) * 60_000)
}

fn earliest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

impl Gate {
    /// The holds that keep the computer awake now, from everything read at `now` (epoch ms).
    pub(crate) fn apply(&mut self, reads: Vec<Read>, options: &KeepAwake, sessions: &Sessions, now: i64) -> Vec<Kept> {
        // A session's own choice wins over the scope: Never drops its work, Always keeps every kind of it.
        let scoped: Vec<Hold> = reads
            .into_iter()
            .filter(|read| match sessions.get(&read.hold.thread) {
                Some(SessionAwake::Never) => false,
                Some(SessionAwake::Always) => true,
                None => (!read.remote || options.remote) && options.counts(read.hold.activity),
            })
            .map(|read| read.hold)
            .collect();
        let keys: HashSet<String> = scoped.iter().map(Hold::key).collect();
        self.first_seen.retain(|key, _| keys.contains(key));
        self.slept.retain(|key| keys.contains(key));
        for key in &keys {
            self.first_seen.entry(key.clone()).or_insert(now);
        }

        // Sessions: since when each holds, across a short break.
        self.sessions.retain(|_, (_, last)| now - *last <= SESSION_BREAK_MS);
        for thread in scoped
            .iter()
            .map(|hold| &hold.thread)
            .filter(|thread| !thread.is_empty())
        {
            let entry = self.sessions.entry(thread.clone()).or_insert((now, now));
            entry.1 = now;
        }
        // All work together: since when anything holds, without a break.
        if scoped.is_empty() {
            self.total = None;
        } else if self.total.is_none() {
            self.total = Some((now, false));
        }
        let total_ends = self
            .total
            .and_then(|(since, _)| minutes(options.total_minutes).map(|limit| since + limit));
        if let Some((_, spent)) = &mut self.total
            && total_ends.is_some_and(|ends| now >= ends)
        {
            *spent = true;
        }
        if self.total.is_some_and(|(_, spent)| spent) {
            return Vec::new();
        }

        scoped
            .into_iter()
            .filter(|hold| !self.slept.contains(&hold.key()))
            .filter_map(|hold| {
                let task_ends = matches!(hold.activity, Activity::Command | Activity::Subagent)
                    .then(|| minutes(options.task_minutes))
                    .flatten()
                    .map(|limit| hold.since.unwrap_or(self.first_seen[&hold.key()]) + limit);
                let session_ends = self
                    .sessions
                    .get(&hold.thread)
                    .and_then(|(since, _)| minutes(options.session_minutes).map(|limit| since + limit));
                let ends_at = [task_ends, session_ends, total_ends, hold.until]
                    .into_iter()
                    .fold(None, earliest);
                (ends_at.is_none_or(|ends| now < ends)).then_some(Kept { hold, ends_at })
            })
            .collect()
    }

    /// Let it sleep: the holds kept now hold no more. New work holds again.
    pub(crate) fn sleep(&mut self, kept: &[Kept]) {
        self.slept.extend(kept.iter().map(|kept| kept.hold.key()));
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
