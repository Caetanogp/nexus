//! The cloud session moments this app already heard from a connected machine, so the same turn end or question does
//! not show twice. Gateway also turns a cloud session's history into `sessions.*` notifications (`sessions.needs_you`,
//! `sessions.finished`, `sessions.failed`), which this computer collects as a notification device
//! ([`crate::path_notices`]).
//!
//! The app records each moment a connected machine sends ([`record`]), whether or not the person's rules show it. A
//! collected session notice names only its inbox item; the loop reads that item's source (`{ "type": "session",
//! "machineId", "threadId" }`, [`session_source`]). One heard moment stands for one copy of the same kind, for
//! [`WINDOW`] ([`Heard::take`]). So a moment the app did not hear, such as a turn that ended while it was offline,
//! still shows: a notice shown twice is better than one the person never sees.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::notify_rules::Moment;

/// How long a moment heard from a machine stands for Gateway's copy: Gateway sends it after the host uploads the
/// history (every few seconds) and the device collects (every 30 s, longer after failures).
pub const WINDOW: Duration = Duration::from_secs(10 * 60);

/// Whether a notification kind is one of Gateway's cloud session moments.
pub fn session_kind(kind: &str) -> bool {
    kind.starts_with("sessions.")
}

/// Gateway's notification kind for a session's `moment`. None for one it does not send.
fn kind_of(moment: Moment) -> Option<&'static str> {
    match moment {
        Moment::NeedsYou => Some("sessions.needs_you"),
        Moment::Finished => Some("sessions.finished"),
        Moment::Error => Some("sessions.failed"),
        Moment::PullRequest { .. } => None,
    }
}

/// The session an inbox item is about: its machine and thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSource {
    pub machine: String,
    pub thread: String,
}

/// The first session source of an inbox item (`GET /v1/notifications`'s item), if it has one.
pub fn session_source(item: &Value) -> Option<SessionSource> {
    item.get("sources")?.as_array()?.iter().find_map(|source| {
        let text = |name: &str| source.get(name).and_then(Value::as_str).filter(|v| !v.is_empty());
        if text("type")? != "session" {
            return None;
        }
        Some(SessionSource {
            machine: text("machineId")?.to_string(),
            thread: text("threadId")?.to_string(),
        })
    })
}

/// One moment heard and not yet matched with Gateway's copy.
struct Entry {
    kind: &'static str,
    machine: String,
    thread: String,
    at: Instant,
}

/// The moments heard, oldest first.
#[derive(Default)]
pub struct Heard {
    seen: Mutex<Vec<Entry>>,
}

impl Heard {
    /// The moments still within [`WINDOW`] of `now`; the older ones go.
    fn current(&self, now: Instant) -> std::sync::MutexGuard<'_, Vec<Entry>> {
        let mut seen = self.seen.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        seen.retain(|entry| now.saturating_duration_since(entry.at) < WINDOW);
        seen
    }

    /// A `moment` of `thread` on `machine` reached the app at `now`.
    pub fn record(&self, moment: Moment, machine: &str, thread: &str, now: Instant) {
        let Some(kind) = kind_of(moment) else {
            return;
        };
        self.current(now).push(Entry {
            kind,
            machine: machine.to_string(),
            thread: thread.to_string(),
            at: now,
        });
    }

    /// Whether the app heard the moment a notice of `kind` is about. It is used up: the next copy needs another.
    pub fn take(&self, kind: &str, machine: &str, thread: &str, now: Instant) -> bool {
        let mut seen = self.current(now);
        let found = seen
            .iter()
            .position(|entry| entry.kind == kind && entry.machine == machine && entry.thread == thread);
        found.map(|at| seen.remove(at)).is_some()
    }

    /// Whether any moment heard waits for its copy at `now`.
    pub fn any(&self, now: Instant) -> bool {
        !self.current(now).is_empty()
    }
}

/// The app's one record.
pub fn heard() -> &'static Heard {
    static HEARD: OnceLock<Heard> = OnceLock::new();
    HEARD.get_or_init(Heard::default)
}

/// A `moment` of `thread` on `machine` reached the app now.
pub fn record(moment: Moment, machine: &str, thread: &str) {
    heard().record(moment, machine, thread, Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_heard_moment_stands_for_one_copy_of_its_own() {
        let heard = Heard::default();
        let start = Instant::now();
        assert!(!heard.any(start));
        heard.record(Moment::Finished, "m1", "t1", start);
        assert!(heard.any(start));
        assert!(!heard.take("sessions.finished", "m1", "t2", start), "another session");
        assert!(!heard.take("sessions.finished", "m2", "t1", start), "another machine");
        assert!(!heard.take("sessions.needs_you", "m1", "t1", start), "another kind");
        assert!(heard.take("sessions.finished", "m1", "t1", start + Duration::from_secs(60)));
        assert!(
            !heard.take("sessions.finished", "m1", "t1", start + Duration::from_secs(90)),
            "a later turn end the app did not hear still shows"
        );
        assert!(!heard.any(start));
    }

    #[test]
    fn a_heard_moment_ends_with_its_window_and_a_pull_request_is_not_one() {
        let heard = Heard::default();
        let start = Instant::now();
        heard.record(Moment::PullRequest { taken: false }, "m1", "t1", start);
        assert!(!heard.any(start));
        heard.record(Moment::Error, "m1", "t1", start);
        assert!(!heard.take("sessions.failed", "m1", "t1", start + WINDOW));
        assert!(!heard.any(start + WINDOW));
    }

    #[test]
    fn reads_the_session_source_of_an_inbox_item() {
        let item = json!({ "id": "ntf_1", "kind": "sessions.needs_you", "sources": [
            { "type": "user", "id": "usr_1" },
            { "type": "session", "machineId": "m1", "threadId": "t1", "seq": 3 },
        ] });
        assert_eq!(
            session_source(&item),
            Some(SessionSource {
                machine: "m1".into(),
                thread: "t1".into()
            })
        );
        assert_eq!(
            session_source(&json!({ "sources": [{ "type": "session", "machineId": "m1" }] })),
            None
        );
        assert_eq!(session_source(&json!({})), None);
    }

    #[test]
    fn only_gateways_session_kinds() {
        assert!(session_kind("sessions.needs_you"));
        assert!(session_kind("sessions.finished"));
        assert!(!session_kind("usage.month_report"));
    }
}
