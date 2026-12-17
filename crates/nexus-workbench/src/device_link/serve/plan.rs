//! The `serve` socket's choices, as plain functions: which sessions go first, what an `append` holds, and the status a
//! session's list row shows.

use std::cmp::Reverse;

use nexus_link::serve_message::{EVENTS_PER_APPEND, Event, MAX_EVENT, omitted, time_ms};
use serde_json::Value;

use crate::store::Served;

/// An `append` stays this far under the 4 MiB frame, for its own fields.
const APPEND_BYTES: usize = 3 * 1024 * 1024;

/// The status the session server shows: `running`, `completed`, `interrupted`, `error` or `idle`. A session waiting
/// for the person (an approval or a question) is at work, so it reads `running`; a quiet one with history reads
/// `completed`.
pub(crate) fn status(local: &str, last: i64) -> &'static str {
    match local {
        "starting" | "running" | "approval" => "running",
        "interrupted" => "interrupted",
        "error" => "error",
        _ if last > 0 => "completed",
        _ => "idle",
    }
}

/// Whether a session's agent is at work now.
pub(crate) fn live(served: &Served) -> bool {
    status(&served.status, served.last) == "running"
}

/// The order sessions upload in: live sessions first, then the most recently updated.
pub(crate) fn order(sessions: &mut [Served]) {
    sessions.sort_by_key(|session| (!live(session), Reverse(session.updated_at), session.sync_id.clone()));
}

/// How long Gateway's queue keeps a `send`: a message to a sleeping computer still runs when it wakes.
const SEND_LIFETIME_MS: i64 = 24 * 60 * 60 * 1000;
/// How long it keeps any other command: `stop`, `approve`, and the like.
const COMMAND_LIFETIME_MS: i64 = 60_000;

/// When a command from the session server expires: Gateway's `expiresAt` when it says, else its `issuedAt` plus the
/// queue's lifetime for its kind. None when Gateway says neither: the command runs.
pub(crate) fn command_expiry(action: &Value, issued_at: &Value, expires_at: &Value) -> Option<i64> {
    if let Some(at) = time_ms(expires_at) {
        return Some(at);
    }
    let lifetime = match action.get("kind").and_then(Value::as_str) {
        Some("send") => SEND_LIFETIME_MS,
        _ => COMMAND_LIFETIME_MS,
    };
    time_ms(issued_at).map(|at| at.saturating_add(lifetime))
}

/// The longest a request from the socket stays admissible: inside every operation's admission
/// (`computer::link_request`), which refuses a longer one.
const REQUEST_TTL_MS: i64 = 15_000;

/// When a request from the session server expires, issued `now`: Gateway's `expiresAt` when it says, never later than
/// [`REQUEST_TTL_MS`] from now. A time already past stays past, so the link's admission refuses the request.
pub(crate) fn request_expiry(now: i64, expires_at: &Value) -> i64 {
    let latest = now.saturating_add(REQUEST_TTL_MS);
    time_ms(expires_at).map_or(latest, |at| at.min(latest))
}

/// Whether a served session's sealed copy goes once Gateway holds it whole. Off until a released phone reads the
/// session server: while off, every session stays on sealed sync too, and a sealed copy deleted before seals again
/// under a new id (`Workbench::held_sessions`), so phones that read only sealed sync still see every session.
pub(crate) const SEALED_COPIES_GO: bool = false;

/// Whether a session's sealed copy and key copies go now: Gateway's session server holds its last event (`held`,
/// numbered from 0, against `last`, numbered from 1), and sealed sync put a copy in Gateway (`confirmed` events, or a
/// key `epoch` for a staged batch).
pub(crate) fn sealed_copy_goes(held: Option<i64>, last: i64, confirmed: i64, epoch: Option<u64>) -> bool {
    whole(held, last) && (confirmed > 0 || epoch.is_some())
}

/// Whether Gateway's session server holds a session's last event: `held` numbers from 0, `last` from 1.
pub(crate) fn whole(held: Option<i64>, last: i64) -> bool {
    held.is_some_and(|held| last > 0 && held == last - 1)
}

/// One event as the session server stores it: the device link's own event object (`watch.rs`) without its `seq`,
/// which goes beside it. Gateway gives it to phones as `{...event, "seq": n}`, as the link does. An object over
/// 256 KiB goes as [`omitted`] under its own seq.
pub(crate) fn event(mut object: Value) -> Option<Event> {
    let fields = object.as_object_mut()?;
    let seq = fields.remove("seq")?.as_i64()?;
    let at = fields.get("at").and_then(Value::as_i64).unwrap_or(0);
    let bytes = object.to_string().len();
    let event = if bytes > MAX_EVENT { omitted(bytes) } else { object };
    Some(Event { seq, at, event })
}

/// The events of one `append`, from the link's event objects in order: at most [`EVENTS_PER_APPEND`] and about
/// 3 MiB, and never past a gap in the numbers.
pub(crate) fn append(objects: Vec<Value>) -> Vec<Event> {
    let mut events: Vec<Event> = Vec::new();
    let mut bytes = 0;
    for event in objects.into_iter().take(EVENTS_PER_APPEND).map_while(event) {
        if events.last().is_some_and(|last| last.seq + 1 != event.seq) {
            break;
        }
        let size = event.event.to_string().len() + 64;
        if !events.is_empty() && bytes + size > APPEND_BYTES {
            break;
        }
        bytes += size;
        events.push(event);
    }
    events
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn served(id: &str, status: &str, updated_at: i64) -> Served {
        Served {
            local: id.into(),
            sync_id: id.into(),
            title: String::new(),
            agent: "claude".into(),
            model: None,
            status: status.into(),
            archived: false,
            updated_at,
            project_name: String::new(),
            project_path: String::new(),
            last: 3,
        }
    }

    #[test]
    fn live_sessions_go_first_then_the_newest() {
        let mut sessions = vec![
            served("old", "idle", 1),
            served("new", "idle", 9),
            served("working", "running", 2),
            served("asking", "approval", 3),
        ];
        order(&mut sessions);
        let ids: Vec<&str> = sessions.iter().map(|session| session.local.as_str()).collect();
        assert_eq!(ids, ["asking", "working", "new", "old"]);
    }

    #[test]
    fn a_command_lives_as_long_as_gateways_queue_keeps_it() {
        let issued = json!(1_000_000);
        let send = json!({"kind": "send", "text": "hi"});
        let stop = json!({"kind": "stop"});
        assert_eq!(
            command_expiry(&send, &issued, &Value::Null),
            Some(1_000_000 + SEND_LIFETIME_MS)
        );
        assert_eq!(command_expiry(&stop, &issued, &Value::Null), Some(1_060_000));
        assert_eq!(
            command_expiry(&stop, &issued, &json!(5_000_000)),
            Some(5_000_000),
            "Gateway's own expiry"
        );
        assert_eq!(command_expiry(&stop, &Value::Null, &Value::Null), None);
    }

    #[test]
    fn a_request_expires_when_gateway_says_within_the_admission() {
        let now = 1_000_000;
        assert_eq!(request_expiry(now, &json!(now + 4_000)), now + 4_000);
        assert_eq!(
            request_expiry(now, &json!(now + 120_000)),
            now + REQUEST_TTL_MS,
            "within every operation's admission"
        );
        assert_eq!(
            request_expiry(now, &json!(now - 1)),
            now - 1,
            "expired in Gateway's queue"
        );
        assert_eq!(request_expiry(now, &Value::Null), now + REQUEST_TTL_MS);
    }

    #[test]
    fn a_sealed_copy_goes_only_once_gateway_holds_every_event() {
        assert!(sealed_copy_goes(Some(4), 5, 5, Some(1)), "seqs 0..=4 are events 1..=5");
        assert!(!sealed_copy_goes(Some(3), 5, 5, Some(1)), "one event short");
        assert!(!sealed_copy_goes(None, 5, 5, Some(1)), "Gateway holds nothing");
        assert!(
            !sealed_copy_goes(Some(4), 5, 0, None),
            "never sealed: nothing to delete"
        );
        assert!(
            sealed_copy_goes(Some(4), 5, 0, Some(1)),
            "a staged batch may be in Gateway"
        );
    }

    #[test]
    fn the_list_row_reads_the_servers_statuses() {
        assert_eq!(status("approval", 4), "running");
        assert_eq!(status("idle", 4), "completed");
        assert_eq!(status("idle", 0), "idle");
        assert_eq!(status("interrupted", 4), "interrupted");
    }

    #[test]
    fn an_append_carries_the_links_event_without_its_seq_and_leaves_a_large_one_out() {
        let link = |seq: i64, body: &str| json!({"version": 1, "at": seq * 10, "thread": {"title": "t"}, "eventJson": body, "seq": seq});
        let events = append(vec![
            link(0, r#"{"kind":"user","text":"hi"}"#),
            link(1, &"x".repeat(MAX_EVENT)),
            link(2, "{}"),
            link(4, "{}"),
        ]);
        let seqs: Vec<i64> = events.iter().map(|event| event.seq).collect();
        assert_eq!(seqs, [0, 1, 2], "never past a gap");
        let mut same = link(0, r#"{"kind":"user","text":"hi"}"#);
        same.as_object_mut().map(|object| object.remove("seq"));
        assert_eq!(events[0].event, same, "the link's object, as it is");
        assert_eq!(events[1].event["kind"], "omitted");
        assert_eq!(events[1].event["reason"], "too_large");
        let many: Vec<Value> = (0..150).map(|seq| link(seq, "{}")).collect();
        assert_eq!(append(many).len(), EVENTS_PER_APPEND);
    }
}
