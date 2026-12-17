//! Sends a session's message counts (`message_counts`) to Gateway: after a turn ends, at most once a minute, and once
//! more when the session ends. The host decides whether anything is read or sent ([`Host::message_counts_on`]).
//!
//! Nothing here waits on a turn. The periodic send runs on its own task, reads the store on a blocking thread, and
//! drops every failure. The send at the end waits at most [`FINAL_WAIT`], after the agent has stopped.

use std::time::Instant;

use serde_json::Value;

use crate::message_counts::{Counts, CountsUpload, FINAL_WAIT};
use crate::{Live, Result, Workbench, linked, now_ms};

impl Workbench {
    /// A turn of the running agent ended: sends its Gateway session's counts, unless one went within the minute.
    pub(crate) fn message_counts_after_turn(&self, thread_id: &str, live: &Live) {
        if !self.inner.host.message_counts_on() {
            return;
        }
        let Some(session) = live.state().nexus_session.clone() else {
            return;
        };
        let due = self.uploads().due(&session, Instant::now(), false);
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if due {
            let (this, thread_id) = (self.clone(), thread_id.to_string());
            runtime.spawn(async move { this.send_message_counts(&thread_id, &session).await });
        }
    }

    /// The agent stopped: sends the Gateway session's counts once more, before the session is ended.
    pub(crate) async fn message_counts_at_end(&self, thread_id: &str, session: &str) {
        if !self.inner.host.message_counts_on() || !self.uploads().due(session, Instant::now(), true) {
            return;
        }
        let _ = tokio::time::timeout(FINAL_WAIT, self.send_message_counts(thread_id, session)).await;
    }

    async fn send_message_counts(&self, thread_id: &str, session: &str) {
        let this = self.clone();
        let (thread, id) = (thread_id.to_string(), session.to_string());
        let prepared = tokio::task::spawn_blocking(move || this.prepare_message_counts(&thread, &id)).await;
        let (body, as_of) = match prepared {
            Ok(Ok(Some(counted))) => counted,
            Ok(Ok(None)) => return,
            Ok(Err(error)) => {
                eprintln!("nexus-workbench: {thread_id}: message counts: {error}");
                return;
            }
            Err(_) => return,
        };
        if !self.uploads().news(session, as_of) {
            return;
        }
        let outcome: CountsUpload = self.inner.host.upload_message_counts(session.to_string(), body).await;
        self.uploads().record(session, as_of, outcome);
    }

    /// Reads what is new since the last read into the thread's saved counts, and the body to send for `session`.
    fn prepare_message_counts(&self, thread_id: &str, session: &str) -> Result<Option<(Value, i64)>> {
        let reader = self.reader();
        let mut counts: Counts = reader
            .message_counts(thread_id)?
            .and_then(|saved| serde_json::from_str(&saved).ok())
            .unwrap_or_default();
        counts.fold_events(&reader.events_after(thread_id, counts.seq)?);
        counts.fold_inbox(&reader.inbox_sent_by(thread_id, counts.inbox)?);
        counts.fold_reports(&reader.reports_by(thread_id, counts.reports)?, now_ms());
        let children: Vec<(String, i64)> = reader
            .children(thread_id)?
            .into_iter()
            .filter(|child| child.summary.spawned_by.as_deref() == Some(linked::SPAWNED_BY_AGENT))
            .map(|child| (child.summary.id, child.summary.created_at))
            .collect();
        counts.fold_children(&children);
        let saved = serde_json::to_string(&counts).map_err(|error| error.to_string())?;
        self.store().save_message_counts(thread_id, &saved)?;
        let parent = match reader
            .thread(thread_id)?
            .and_then(|record| record.summary.parent_thread_id)
        {
            Some(parent) => reader
                .thread(&parent)?
                .and_then(|record| record.summary.nexus_sessions.last().cloned()),
            None => None,
        };
        Ok(counts.body(session, parent.as_deref()))
    }

    fn uploads(&self) -> std::sync::MutexGuard<'_, crate::message_counts::Uploads> {
        self.inner
            .message_uploads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
