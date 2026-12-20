//! Streamed text to the screen through the "Show replies" filter ([`crate::reply_stream`]): what it lets through, what
//! its clock lets out later, and what happens to held text when a message or turn ends.

use crate::draft_boundary::{DraftBoundary, DraftTarget, Publication, ReplyStop};
use crate::event::{Delta, WbEvent};
use crate::reply_stream::{Key, ReplyStreaming};
use crate::{Emit, Live, LiveState, Sent, Workbench, delta_due, delta_suffix};
use nexus_task::SpawnBoxed;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

impl Workbench {
    pub(crate) fn reply_delta(&self, thread_id: &str, live: &Live, key: Key, text: &str) {
        let mode = self.reply_streaming();
        let now = Instant::now();
        let producer = self.with_reply_producer(thread_id, live, |state, producer| {
            if state.done {
                return None;
            }
            // The reply boundary flushes text received while the process stop starts.
            if !live
                .partial
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .delta(&key.0, key.1.as_deref(), text)
            {
                return None;
            }
            let visible = self.emits_scope(&producer.scope);
            if let Some(text) = state.replies.delta(mode, &key, text, now)
                && (mode != ReplyStreaming::Word || delta_due(&mut state.last_delta, &key.1, now))
                && visible
            {
                if mode == ReplyStreaming::Word {
                    state.replies.published(&key);
                }
                self.show_reply(thread_id, &mut state.streamed, key, text);
            }
            let arm = state.replies.next_due().is_some() && !state.reply_timer;
            state.reply_timer |= arm;
            arm.then(|| producer.clone())
        });
        if let Some(producer) = producer.flatten() {
            self.arm_reply_flush(thread_id, producer);
        }
    }

    /// Hold the producer's state through publication. Unregister takes the same lock
    /// before it removes the producer and lets a replacement register.
    pub(super) fn with_reply_producer<T>(
        &self,
        thread_id: &str,
        live: &Live,
        apply: impl FnOnce(&mut LiveState, &Arc<Live>) -> T,
    ) -> Option<T> {
        let mut state = live.state();
        let producer = self
            .live(thread_id)
            .filter(|current| std::ptr::eq(current.as_ref(), live))?;
        Some(apply(&mut state, &producer))
    }

    /// Sends `text`, a streamed message's text as the screen should now have it, as a `wb:delta`.
    /// Keep the stream state locked through emission so a boundary cannot pass a delta already taken from the filter.
    fn show_reply(&self, thread_id: &str, streamed: &mut HashMap<Key, Sent>, (id, parent): Key, text: String) {
        // Only what the screen does not have yet: the whole text every 50 ms made a long answer cost O(n²).
        let (text, offset) = delta_suffix(streamed, &id, &parent, text);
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
    fn arm_reply_flush(&self, thread_id: &str, live: Arc<Live>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            live.state().reply_timer = false;
            return;
        };
        let this = self.clone();
        let thread_id = thread_id.to_string();
        runtime.spawn_boxed(async move {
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
                if !this.flush_due_replies(&thread_id, &live, Instant::now()) {
                    return;
                }
            }
        });
    }

    pub(crate) fn flush_due_replies(&self, thread_id: &str, live: &Live, now: Instant) -> bool {
        self.with_reply_producer(thread_id, live, |state, producer| {
            if state.done {
                return false;
            }
            let due = state.replies.due(now);
            if self.emits_scope(&producer.scope) {
                for (key, text) in due {
                    self.show_reply(thread_id, &mut state.streamed, key, text);
                }
            }
            true
        })
        .unwrap_or(false)
    }

    /// The lead turn ends. A sub-agent may still be writing.
    pub(crate) fn end_main_replies(&self, thread_id: &str, live: &Live) {
        self.settle_replies(thread_id, live, DraftBoundary::turn_end());
    }

    /// Shows the held text of the messages in the target, then forgets them.
    pub(crate) fn finish_replies(&self, thread_id: &str, live: &Live, target: DraftTarget<'_>) {
        let _ = self.with_reply_producer(thread_id, live, |state, producer| {
            self.finish_replies_locked(thread_id, producer, state, target);
        });
    }

    fn finish_replies_locked(&self, thread_id: &str, live: &Live, state: &mut LiveState, target: DraftTarget<'_>) {
        let held = state.replies.finish(target);
        if self.emits_scope(&live.scope) {
            for (key, text) in held {
                self.show_reply(thread_id, &mut state.streamed, key, text);
            }
        }
        target.remove_from(&mut state.streamed);
    }

    pub(super) fn stop_reply_input(&self, thread_id: &str, live: &Live, state: &mut LiveState, stop: ReplyStop) {
        let boundary = DraftBoundary::stop(stop);
        live.partial.lock().unwrap_or_else(|p| p.into_inner()).settle(&boundary);
        self.settle_replies_locked(thread_id, live, state, boundary);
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
            let _ = self.with_reply_producer(&thread_id, live, |state, producer| {
                self.stop_reply_input(&thread_id, producer, state, ReplyStop::Run);
            });
        }
    }

    /// Settle drafts before publishing their boundary. Final text and TurnEnd discard the drafts they replace.
    /// A sub-agent's end, an error or a new session shows held text before clearing it.
    pub(crate) fn replies_before(&self, thread_id: &str, live: &Live, event: &WbEvent) {
        if let Some(boundary) = DraftBoundary::of(event) {
            self.settle_replies(thread_id, live, boundary);
        }
    }

    pub(crate) fn withdraw_reply(&self, thread_id: &str, live: &Live, id: &str, parent: Option<&str>) {
        let target = DraftTarget::Item { id, parent };
        // Keep the timer behind the withdrawal. A run is marked done before it can be replaced.
        let mut state = live.state();
        if state.done {
            return;
        }
        live.partial.lock().unwrap_or_else(|p| p.into_inner()).withdraw(target);
        state.replies.discard(target);
        target.remove_from(&mut state.streamed);
        // A snapshot read can have shown the draft even if the timer has not published it.
        if self.emits_scope(&live.scope) {
            self.inner
                .host
                .emit(Emit::Delta(Delta::withdraw(thread_id, id, parent)));
        }
    }

    fn settle_replies(&self, thread_id: &str, live: &Live, boundary: DraftBoundary<'_>) {
        let _ = self.with_reply_producer(thread_id, live, |state, producer| {
            self.settle_replies_locked(thread_id, producer, state, boundary);
        });
    }

    fn settle_replies_locked(&self, thread_id: &str, live: &Live, state: &mut LiveState, boundary: DraftBoundary<'_>) {
        match boundary.publication {
            Publication::Keep => {}
            Publication::Discard => {
                state.replies.discard(boundary.target);
                boundary.target.remove_from(&mut state.streamed);
            }
            Publication::Flush => self.finish_replies_locked(thread_id, live, state, boundary.target),
        }
    }

    /// Schedules a full replay of the visible session's current drafts from its live producer.
    pub fn request_reply_replay(&self, thread_id: &str) {
        let Some(live) = self.live(thread_id) else {
            return;
        };
        let arm = self.with_reply_producer(thread_id, &live, |state, producer| {
            if state.done || !self.emits_scope(&producer.scope) {
                return false;
            }
            state.streamed.clear();
            state.replies.screen_reloaded(Instant::now());
            let arm = state.replies.next_due().is_some() && !state.reply_timer;
            if arm {
                state.reply_timer = true;
            }
            arm
        });
        if arm == Some(true) {
            self.arm_reply_flush(thread_id, live);
        }
    }
}
