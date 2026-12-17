//! A phone watching one session: its backlog after `after`, then live events from the local store, the session's
//! summary when it changes, and the control state on `watch` and whenever it changes. Each send waits for room on the
//! link, so a backlog larger than the link's outbox goes out in full. A watch that has to end says so with an `error`
//! that names its thread.

use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use nexus_link::message::{Control, EVENTS_PER_MESSAGE, Events, Message, Thread};
use serde_json::{Map, Value, json};

use crate::Workbench;
use crate::session_sync::control_loop::Performer;
use crate::session_sync::{Backend, ContentPolicy, Plaintext};

/// How often the store is read for new events. Local reads only.
const TICK: Duration = Duration::from_millis(250);
/// How often the control state is worked out again.
const CONTROL_EVERY: u32 = 8;

/// Sends one message to the phone, waiting for room on its link. False once the link is gone, or stuck too long.
pub(crate) type Send = Arc<dyn Fn(Message) -> BoxFuture<'static, bool> + std::marker::Send + Sync>;

/// One event as the phone opens it from history: the sealed plaintext, and its zero-based number.
pub(super) fn event_object(header: &crate::session_sync::PrivateThread, event: crate::session_sync::RawEvent) -> Value {
    let plain = Plaintext {
        version: 1,
        at: event.at,
        thread: crate::session_sync::PrivateThread {
            origin: header.origin.clone(),
            local_id: header.local_id.clone(),
            title: header.title.clone(),
            project_name: header.project_name.clone(),
            project_path: header.project_path.clone(),
        },
        event_json: event.body,
    };
    let mut value = serde_json::to_value(plain).unwrap_or(Value::Null);
    if let Some(object) = value.as_object_mut() {
        object.insert("seq".into(), json!(event.seq - 1));
    }
    value
}

/// The local event a watch starts after: the phone's zero-based `after` is local `after + 1`. None or a negative number
/// is the whole session; a number past the end (the phone's "no backlog") is the end.
pub(crate) fn start_after(after: Option<i64>, last: i64) -> i64 {
    match after {
        Some(after) if after >= 0 => after.saturating_add(1).min(last),
        _ => 0,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn watch(
    wb: Workbench,
    backend: Arc<dyn Backend>,
    phone: String,
    local: String,
    thread: String,
    after: Option<i64>,
    performer: Arc<dyn Performer>,
    send: Send,
) {
    let mut control: Option<(bool, Option<&'static str>)> = None;
    let mut summary: Option<Value> = None;
    let mut cursor = start_after(after, wb.store().link_last_seq(&local).unwrap_or(0));
    let mut tick: u32 = 0;
    loop {
        if tick.is_multiple_of(CONTROL_EVERY) {
            // Content leaves this computer only as the organization allows.
            let content = matches!(
                wb.sync_policy(backend.as_ref()).await,
                Ok(ContentPolicy::UserOnly | ContentPolicy::UserAndOrgAdmins)
            );
            if !content {
                let off = Message::Control(Control {
                    thread_id: thread.clone(),
                    enabled: false,
                    reason: Some("policy".into()),
                });
                if send(off).await {
                    send(Message::watch_error(
                        &thread,
                        "content_stays",
                        "Your organization keeps session content on this computer.",
                    ))
                    .await;
                }
                return;
            }
            let now = wb
                .control_state(backend.as_ref(), Some(&phone), &local, performer.as_ref())
                .await;
            if control != Some(now) {
                control = Some(now);
                let (enabled, reason) = now;
                if !send(Message::Control(Control {
                    thread_id: thread.clone(),
                    enabled,
                    reason: reason.map(String::from),
                }))
                .await
                {
                    return;
                }
            }
        }
        tick = tick.wrapping_add(1);
        loop {
            // Bound first: the store's guard is not held across the send.
            let target = wb.store().sync_target(&local);
            let target = match target {
                Ok(Some(target)) if target.identity == *backend.identity() && target.sync_id == thread => target,
                _ => {
                    // The session is no longer synced here for this account: the phone follows it from Gateway.
                    send(Message::watch_error(
                        &thread,
                        "watch_ended",
                        "This session is no longer followed on this computer.",
                    ))
                    .await;
                    return;
                }
            };
            let read = wb.store().link_events(&target, cursor, EVENTS_PER_MESSAGE);
            let Ok((header, events)) = read else { break };
            let full = events.len() == EVENTS_PER_MESSAGE;
            let Some(last) = events.last().map(|event| event.seq) else {
                break;
            };
            cursor = last;
            let events = events.into_iter().map(|event| event_object(&header, event)).collect();
            if !send(Message::Events(Events {
                thread_id: thread.clone(),
                events,
            }))
            .await
            {
                return;
            }
            if !full {
                break;
            }
        }
        if let Ok(record) = wb.record(&local) {
            let now = json!({
                "title": record.summary.title,
                "status": record.summary.status,
                "lastSeq": cursor - 1,
                "model": record.summary.model,
                "agent": record.summary.agent,
                "updatedAt": record.summary.updated_at,
            });
            if summary.as_ref() != Some(&now) {
                let fields: Map<String, Value> = now.as_object().cloned().unwrap_or_default();
                summary = Some(now);
                if !send(Message::Thread(Thread {
                    thread_id: thread.clone(),
                    summary: fields,
                }))
                .await
                {
                    return;
                }
            }
        }
        tokio::time::sleep(TICK).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_watch_starts_where_the_phone_left_off() {
        assert_eq!(start_after(None, 40), 0, "the whole session");
        assert_eq!(start_after(Some(-1), 40), 0);
        assert_eq!(start_after(Some(4), 40), 5, "after event 4 is after local event 5");
        assert_eq!(
            start_after(Some(9_007_199_254_740_991), 40),
            40,
            "no backlog: live from the end"
        );
    }
}
