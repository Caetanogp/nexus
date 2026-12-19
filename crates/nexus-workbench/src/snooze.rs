//! Putting a session aside: snoozed until a time, or settled once its pull request merged. Both keep the
//! session and its worktree; the sidebar only lists it in a folded group ("Snoozed", "Settled") instead of with the
//! active ones.
//!
//! A snooze is a wake time, stored with the session: the session is snoozed while the clock is before it, so it comes
//! back at its time with nothing to run. It comes back early when it needs the person (`Workbench::change_at` clears it
//! when the session asks for an approval or a question) and when its pull request watch tells news (`Workbench::wake`,
//! from the app's pr_watch.rs).
//!
//! Settling reads the merge the app's pull request watch already reads: no lookup of its own. A merged pull request
//! settles its session once (`settled_by` keeps its number), so a session the person resumed on the same branch is not
//! settled again by the same merge. A busy session never settles: the watch reads the pull request again when its turn
//! ends. "Keep in list" (`keep_listed`) opts the session out, and brings a settled one back.
//!
//! A merge settles only a session with no work left ([`free`]): an orchestrator is idle while it waits on its
//! subsessions, a wake-up, background work or CI. The watch adds the pull request side: none of the session's or its
//! subsessions' pull requests is open, and the agent had a turn to react to a merge the watch told it of.

use serde::{Deserialize, Serialize};

use crate::event::ThreadSummary;

/// Where the session stands, aside from the active list. Every field is stored; an active session writes none of
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Aside {
    /// Snoozed until this time (ms since the epoch). A time in the past is awake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<i64>,
    /// When its pull request's merge settled it; None while it is in the active list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<i64>,
    /// The pull request whose merge settled it. Kept after the session comes back: that merge does not settle it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_by: Option<u64>,
    /// The person opted out: a merge never settles it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_listed: bool,
    /// A subsession only: the head of its branch whose merge into its parent's branch archived it
    /// (`linked/merged.rs`). Kept after the person restores it: no merge archives it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_head: Option<String>,
}

/// Whether the session is snoozed at `now`.
pub fn snoozed(summary: &ThreadSummary, now: i64) -> bool {
    summary.aside.snoozed_until.is_some_and(|until| until > now)
}

/// Why a dormant session takes no message from an agent: it is archived or settled ([`ThreadSummary::dormant`]).
pub(crate) const ARCHIVED_REFUSAL: &str = "That session is archived, so it takes no messages. Bring it back with the \
                                           app action session.restore, then message it.";
pub(crate) const SETTLED_REFUSAL: &str = "That session is settled, so it takes no messages. Bring it back with the \
                                          app action session.restore, then message it.";

impl ThreadSummary {
    /// Archived or settled: the session is put to rest. It runs nothing, and only the person's own message starts a
    /// turn in it. An agent or Nexus first brings it back with the app action `session.restore`. A snoozed session is
    /// not dormant: it still works.
    pub fn dormant(&self) -> bool {
        self.archived || self.aside.settled_at.is_some()
    }
}

/// Why `summary`'s session takes no message or automatic turn: None while it is active.
pub(crate) fn dormant_refusal(summary: &ThreadSummary) -> Option<&'static str> {
    if summary.archived {
        Some(ARCHIVED_REFUSAL)
    } else if summary.aside.settled_at.is_some() {
        Some(SETTLED_REFUSAL)
    } else {
        None
    }
}

/// Whether `start`'s error is a dormant session's refusal.
pub(crate) fn is_dormant_refusal(error: &str) -> bool {
    error == ARCHIVED_REFUSAL || error == SETTLED_REFUSAL
}

/// Whether the merge of pull request `number` settles the session: not busy, not archived, not settled yet, not opted
/// out, and not settled by that merge before.
pub fn settles(summary: &ThreadSummary, number: u64) -> bool {
    let aside = &summary.aside;
    !summary.status.busy()
        && !summary.archived
        && aside.settled_at.is_none()
        && !aside.keep_listed
        && aside.settled_by != Some(number)
}

/// Whether the session still has work it committed to, from its live fields: a wait on its subsessions, their unread
/// results, background work it waits on, a wake-up it set, or a start choice the person has not answered. An orchestrator is idle
/// while it waits on these, so idle alone does not mean done. A command that only runs, such as a dev server, holds
/// nothing: the list puts what the agent waits on first, so the cap (`BACKGROUND_LISTED`) never hides it.
pub fn committed(summary: &ThreadSummary) -> bool {
    !summary.waits_on.is_empty()
        || summary.pending_results > 0
        || summary.in_background
        || summary.background.iter().any(|work| work.waits)
        || summary.wake.is_some()
        || !summary.start_choices.is_empty()
}

/// Whether the session has no work left after a merge: nothing it committed to ([`committed`]), and no subsession
/// still at work. A subsession is at work while it is busy or has commitments of its own; an archived one is done.
/// `summary` and `children` need their live fields (`Workbench::fill_live_fields`).
pub fn free(summary: &ThreadSummary, children: &[ThreadSummary]) -> bool {
    !committed(summary)
        && !children
            .iter()
            .any(|child| !child.archived && (child.status.busy() || committed(child)))
}

/// Whether the agent's plan still has a step to do: its latest plan (`plan_steps`) has a step not completed, and the
/// agent wrote that plan at or after `acted`, the person's last message ([`ThreadSummary::acted`]). A plan written
/// before that message is stale: the person has moved on, so it does not hold the session in the list.
pub fn plan_open(plan: &crate::plan_steps::Plan, acted: i64) -> bool {
    plan.updated_at.is_some_and(|at| at >= acted)
        && plan
            .steps
            .iter()
            .any(|step| step.status != crate::plan_steps::StepStatus::Completed)
}

/// Parse the custom form's local date and time. Reject unreadable, nonexistent, or past times.
pub fn custom_time<T: chrono::TimeZone>(value: &str, now: chrono::DateTime<T>) -> Option<i64> {
    let local = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").ok()?;
    let at = now
        .timezone()
        .from_local_datetime(&local)
        .earliest()?
        .timestamp_millis();
    (at > now.timestamp_millis()).then_some(at)
}

/// Tomorrow at 09:00 in the person's local calendar, as the custom form reads it.
pub fn custom_default<T: chrono::TimeZone>(now: chrono::DateTime<T>) -> String {
    now.date_naive()
        .succ_opt()
        .unwrap_or(now.date_naive())
        .and_hms_opt(9, 0, 0)
        .expect("nine is a valid hour")
        .format("%Y-%m-%dT%H:%M")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::ThreadStatus;
    use crate::plan_steps::{Plan, Step, StepStatus};

    fn plan(at: Option<i64>, statuses: &[StepStatus]) -> Plan {
        let steps = statuses
            .iter()
            .enumerate()
            .map(|(index, status)| Step {
                content: format!("step {index}"),
                status: *status,
                active_form: None,
                started_at: None,
                ended_at: None,
                seq: index as i64,
            })
            .collect();
        Plan {
            steps,
            updated_at: at,
            revisions: Vec::new(),
        }
    }

    #[test]
    fn a_plan_with_a_step_left_holds_the_session() {
        use StepStatus::{Completed, InProgress, Pending};
        assert!(plan_open(&plan(Some(20), &[Completed, Pending]), 10), "a step to do");
        assert!(plan_open(&plan(Some(20), &[InProgress]), 10), "a step under way");
        assert!(
            plan_open(&plan(Some(10), &[Pending]), 10),
            "written at the message itself"
        );
        assert!(
            !plan_open(&plan(Some(20), &[Completed, Completed]), 10),
            "every step done"
        );
        assert!(!plan_open(&plan(Some(20), &[]), 10), "an empty plan");
        assert!(!plan_open(&plan(None, &[]), 10), "no plan at all");
        assert!(
            !plan_open(&plan(Some(5), &[Pending]), 10),
            "written before the person's last message: stale"
        );
    }

    #[test]
    fn custom_time_uses_local_time_and_requires_a_future_instant() {
        use chrono::TimeZone;
        let zone = chrono::FixedOffset::west_opt(3 * 3600).expect("a valid UTC offset");
        let now = zone.with_ymd_and_hms(2026, 12, 31, 22, 0, 0).unwrap();
        assert_eq!(custom_default(now), "2027-01-01T09:00");
        assert_eq!(
            custom_time("2027-01-01T09:00", now),
            Some(zone.with_ymd_and_hms(2027, 1, 1, 9, 0, 0).unwrap().timestamp_millis())
        );
        for value in [
            "",
            "garbage",
            "2026-12-31T22:00",
            "2026-12-30T09:00",
            "2026-02-30T09:00",
        ] {
            assert_eq!(custom_time(value, now), None, "{value}");
        }
    }

    fn summary() -> ThreadSummary {
        serde_json::from_value(serde_json::json!({
            "id": "t_1", "projectId": "p", "title": "Fix the login", "agent": "claude", "model": null,
            "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
            "contextTokens": null, "contextWindow": null, "createdAt": 0, "updatedAt": 0, "archived": false,
        }))
        .expect("a summary")
    }

    #[test]
    fn a_snooze_holds_until_its_time_and_not_after() {
        let mut thread = summary();
        assert!(!snoozed(&thread, 1_000), "nothing set: awake");
        thread.aside.snoozed_until = Some(5_000);
        assert!(snoozed(&thread, 1_000));
        assert!(snoozed(&thread, 4_999));
        assert!(!snoozed(&thread, 5_000), "back at its time");
        assert!(!snoozed(&thread, 9_000));
    }

    #[test]
    fn a_merge_settles_an_idle_session_once() {
        let mut thread = summary();
        thread.status = ThreadStatus::Idle;
        assert!(settles(&thread, 7));
        thread.aside.settled_at = Some(1);
        thread.aside.settled_by = Some(7);
        assert!(!settles(&thread, 7), "settled already");
        thread.aside.settled_at = None;
        assert!(
            !settles(&thread, 7),
            "resumed after that merge: the same merge does not settle it again"
        );
        assert!(settles(&thread, 8), "a later pull request's merge does");
    }

    #[test]
    fn a_busy_archived_or_kept_session_never_settles() {
        for status in [ThreadStatus::Starting, ThreadStatus::Running, ThreadStatus::Approval] {
            let mut thread = summary();
            thread.status = status;
            assert!(!settles(&thread, 1), "{status:?} never settles");
        }
        let mut archived = summary();
        archived.archived = true;
        assert!(!settles(&archived, 1));
        let mut kept = summary();
        kept.aside.keep_listed = true;
        assert!(!settles(&kept, 1), "Keep in list opts it out");
    }

    #[test]
    fn work_the_session_committed_to_keeps_it_from_settling() {
        let idle = summary();
        assert!(free(&idle, &[]), "nothing left: free");
        type Case = (&'static str, fn(&mut ThreadSummary));
        let cases: [Case; 5] = [
            ("a wait on subsessions", |t| t.waits_on = vec!["t_2".into()]),
            ("unread results", |t| t.pending_results = 1),
            ("a background hold", |t| t.in_background = true),
            ("background work listed", |t| {
                t.background = vec![crate::event::BackgroundWork {
                    kind: crate::event::BackgroundKind::Agent,
                    title: "CI".into(),
                    started_at: None,
                    waits: true,
                }]
            }),
            ("a wake-up", |t| {
                t.wake = Some(crate::event::Wake {
                    at: 9,
                    set_at: 1,
                    reason: "CI".into(),
                })
            }),
        ];
        for (what, set) in cases {
            let mut thread = summary();
            set(&mut thread);
            assert!(committed(&thread), "{what}");
            assert!(!free(&thread, &[]), "{what} keeps it");
        }
        let mut server = summary();
        server.background_total = 1;
        server.background = vec![crate::event::BackgroundWork {
            kind: crate::event::BackgroundKind::Shell,
            title: "npm run dev".into(),
            started_at: None,
            waits: false,
        }];
        assert!(free(&server, &[]), "a server only runs: it keeps nothing");
    }

    #[test]
    fn a_subsession_at_work_keeps_its_parent_from_settling() {
        let parent = summary();
        let mut child = summary();
        child.id = "t_2".into();
        child.parent_thread_id = Some("t_1".into());
        assert!(free(&parent, std::slice::from_ref(&child)), "an idle child is done");
        child.status = ThreadStatus::Running;
        assert!(!free(&parent, std::slice::from_ref(&child)), "a busy child");
        child.status = ThreadStatus::Idle;
        child.in_background = true;
        assert!(
            !free(&parent, std::slice::from_ref(&child)),
            "a child with background work"
        );
        child.archived = true;
        assert!(free(&parent, &[child]), "an archived child is done");
    }

    #[test]
    fn an_active_session_writes_none_of_it() {
        let json = serde_json::to_value(Aside::default()).expect("json");
        assert_eq!(json, serde_json::json!({}));
        let read: Aside = serde_json::from_value(serde_json::json!({})).expect("older summaries read");
        assert_eq!(read, Aside::default());
    }
}
