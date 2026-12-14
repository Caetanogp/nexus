//! Streamed text to the screen through the "Show replies" filter ([`crate::reply_stream`]): what it lets through, what
//! its clock lets out later, and what a turn's end, a stop or an error lets out at once.

use crate::event::{Delta, TaskStatus, WbEvent};
use crate::reply_stream::Key;
use crate::{Emit, Live, Workbench, delta_suffix};
use std::sync::Arc;
use std::time::Instant;

impl Workbench {
    /// Sends `text`, a streamed message's text as the screen should now have it, as a `wb:delta`.
    pub(crate) fn show_reply(&self, thread_id: &str, live: &Live, (id, parent): Key, text: String) {
        if !self.shown(thread_id) {
            return;
        }
        // Only what the screen does not have yet: the whole text every 50 ms made a long answer cost O(n²).
        let (text, offset) = delta_suffix(&mut live.state().streamed, &id, &parent, text);
        self.inner.host.emit(Emit::Delta(Delta {
            thread_id: thread_id.into(),
            id,
            text,
            parent,
            offset,
        }));
    }

    /// Starts the task that shows held text when it is due; the caller set `reply_timer`. It ends when nothing waits
    /// on the clock, or when the session's run is no longer `live`.
    pub(crate) fn arm_reply_flush(&self, thread_id: &str) {
        let Some(live) = self.live(thread_id) else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            live.state().reply_timer = false;
            return;
        };
        let this = self.clone();
        let thread_id = thread_id.to_string();
        runtime.spawn(async move {
            loop {
                let next = {
                    let state = &mut *live.state();
                    let next = state.replies.next_due();
                    if next.is_none() {
                        state.reply_timer = false;
                    }
                    next
                };
                let Some(at) = next else {
                    return;
                };
                tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await;
                if !this
                    .live(&thread_id)
                    .is_some_and(|current| Arc::ptr_eq(&current, &live))
                {
                    return;
                }
                let due = live.state().replies.due(Instant::now());
                for (key, text) in due {
                    this.show_reply(&thread_id, &live, key, text);
                }
            }
        });
    }

    /// Shows the held text of the messages `ends` picks, which are over, and forgets them.
    pub(crate) fn finish_replies(&self, thread_id: &str, live: &Live, ends: impl Fn(&Key) -> bool) {
        let held = live.state().replies.finish(ends);
        for (key, text) in held {
            self.show_reply(thread_id, live, key, text);
        }
    }

    /// The run `live` stops: what it holds shows, under the session it runs.
    pub(crate) fn stop_replies(&self, live: &Arc<Live>) {
        let thread_id = self
            .inner
            .live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(_, current)| Arc::ptr_eq(current, live))
            .map(|(thread_id, _)| thread_id.clone());
        if let Some(thread_id) = thread_id {
            self.finish_replies(&thread_id, live, |_| true);
        }
    }

    /// Before an event is handled: a final text replaces its draft, and a turn's end, a sub-agent's end, an error or a
    /// new session lets out what is held (the same messages the partial snapshot drops, `stream_snapshot.rs`).
    pub(crate) fn replies_before(&self, thread_id: &str, live: &Live, event: &WbEvent) {
        match event {
            WbEvent::Text { id, parent, .. } => live.state().replies.forget(&(id.clone(), parent.clone())),
            WbEvent::TurnEnd { .. } => self.finish_replies(thread_id, live, |(_, parent)| parent.is_none()),
            WbEvent::Task {
                tool_use_id: Some(call),
                status,
                ..
            } if *status != TaskStatus::Running => {
                self.finish_replies(thread_id, live, |(_, parent)| parent.as_deref() == Some(call.as_str()))
            }
            WbEvent::Session { .. } | WbEvent::Error { .. } => self.finish_replies(thread_id, live, |_| true),
            _ => {}
        }
    }

    /// A screen read the session's log again and dropped its drafts: they go out again soon.
    pub(crate) fn replies_reloaded(&self, thread_id: &str, live: &Arc<Live>) {
        let arm = {
            let state = &mut *live.state();
            state.replies.screen_reloaded(Instant::now());
            let arm = state.replies.next_due().is_some() && !state.reply_timer;
            if arm {
                state.reply_timer = true;
            }
            arm
        };
        if arm {
            self.arm_reply_flush(thread_id);
        }
    }
}
