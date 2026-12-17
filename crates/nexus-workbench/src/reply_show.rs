//! Streamed text to the screen through the "Show replies" filter ([`crate::reply_stream`]): what it lets through, what
//! its clock lets out later, and what happens to held text when a message or turn ends.

use crate::draft_boundary::{DraftBoundary, DraftTarget, Publication};
use crate::event::{Delta, WbEvent};
use crate::reply_stream::{Key, ReplyStreaming};
use crate::{Emit, Live, LiveState, Sent, Workbench, delta_due, delta_suffix};
use std::collections::HashMap;
use std::sync::{Arc, MutexGuard};
use std::time::Instant;

impl Workbench {
    pub(crate) fn reply_delta(&self, thread_id: &str, live: &Live, key: Key, text: &str) {
        let visible = self.shown(thread_id);
        let mode = self.reply_streaming();
        let now = Instant::now();
        let arm = {
            let Some(mut state) = self.current_reply_state(thread_id, live) else {
                return;
            };
            if state.done
                || !live
                    .partial
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .delta(&key.0, key.1.as_deref(), text)
            {
                return;
            }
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
            arm
        };
        if arm {
            self.arm_reply_flush(thread_id);
        }
    }

    fn current_reply_state<'a>(&self, thread_id: &str, live: &'a Live) -> Option<MutexGuard<'a, LiveState>> {
        let state = live.state();
        self.live(thread_id)
            .filter(|registered| std::ptr::eq(registered.as_ref(), live))
            .map(|_| state)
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
                this.flush_due_replies(&thread_id, &live, Instant::now());
            }
        });
    }

    pub(crate) fn flush_due_replies(&self, thread_id: &str, live: &Live, now: Instant) {
        let visible = self.shown(thread_id);
        let Some(mut state) = self.current_reply_state(thread_id, live) else {
            return;
        };
        if state.done {
            return;
        }
        let due = state.replies.due(now);
        if visible {
            for (key, text) in due {
                self.show_reply(thread_id, &mut state.streamed, key, text);
            }
        }
    }

    pub(crate) fn interrupt_replies(&self, thread_id: &str, live: &Live, target: DraftTarget<'_>) {
        self.settle_replies(thread_id, live, DraftBoundary::interruption(target));
    }

    /// Settle the lead turn before its result is logged. A sub-agent may still be writing.
    pub(crate) fn end_main_replies(&self, thread_id: &str, live: &Live) {
        self.settle_replies(thread_id, live, DraftBoundary::turn_end());
    }

    pub(crate) fn stop_lead_replies(
        &self,
        thread_id: &str,
        live: &Live,
        state: &mut LiveState,
        visible: bool,
        pause: bool,
    ) {
        let boundary = DraftBoundary::lead_stop(pause);
        live.partial.lock().unwrap_or_else(|p| p.into_inner()).settle(&boundary);
        self.finish_replies_locked(thread_id, state, visible, boundary.target);
    }

    /// Shows the held text of the messages in the target, then forgets them.
    pub(crate) fn finish_replies(&self, thread_id: &str, live: &Live, target: DraftTarget<'_>) {
        let visible = self.shown(thread_id);
        self.finish_replies_locked(thread_id, &mut live.state(), visible, target);
    }

    fn finish_replies_locked(&self, thread_id: &str, state: &mut LiveState, visible: bool, target: DraftTarget<'_>) {
        let held = state.replies.finish(target);
        if visible {
            for (key, text) in held {
                self.show_reply(thread_id, &mut state.streamed, key, text);
            }
        }
        target.remove_from(&mut state.streamed);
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
            self.finish_replies(&thread_id, live, DraftTarget::All);
        }
    }

    /// Settle drafts before publishing their boundary. Final text and TurnEnd discard the drafts they replace.
    /// A sub-agent's end, an error or a new session shows held text before clearing it.
    pub(crate) fn replies_before(&self, thread_id: &str, live: &Live, event: &WbEvent) {
        if let Some(boundary) = DraftBoundary::of(event) {
            self.settle_replies(thread_id, live, boundary);
        }
    }

    fn settle_replies(&self, thread_id: &str, live: &Live, boundary: DraftBoundary<'_>) {
        match boundary.publication {
            Publication::Keep => {}
            Publication::Discard => {
                let mut state = live.state();
                state.replies.discard(boundary.target);
                boundary.target.remove_from(&mut state.streamed);
            }
            Publication::Withdraw => {
                let visible = self.shown(thread_id);
                let Some(mut state) = self.current_reply_state(thread_id, live) else {
                    return;
                };
                if state.done {
                    return;
                }
                live.partial.lock().unwrap_or_else(|p| p.into_inner()).settle(&boundary);
                let withdrawn = state.replies.withdraw(boundary.target);
                boundary.target.remove_from(&mut state.streamed);
                if visible {
                    for (id, parent) in withdrawn {
                        self.inner
                            .host
                            .emit(Emit::Delta(Delta::withdraw(thread_id, &id, parent.as_deref())));
                    }
                }
            }
            Publication::Flush => self.finish_replies(thread_id, live, boundary.target),
        }
    }

    /// A screen read the session's log again and dropped its drafts: they go out again soon.
    pub(crate) fn replies_reloaded(&self, thread_id: &str, live: &Arc<Live>) {
        let arm = {
            let mut state = live.state();
            state.streamed.clear();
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
