//! Opening a Code session at one of its events, as the Nexus app's message search does (`message-search.tsx`,
//! `timeline-jump.ts`): a sidebar "In messages" hit opens its session, reads older pages until the event is in the
//! transcript, scrolls to the block that holds it ([`crate::code::locate`]) and lights that block for a moment.
//! Another session opening drops the jump with its view.

use gpui_kit::*;

use super::{View, Workspace};
use crate::code;
use nexus_desktop_code_view::jump::FLASH;
pub(super) use nexus_desktop_code_view::jump::Jump;

impl Workspace {
    /// Open Code session `id` at event `seq`.
    pub(super) fn open_code_at(&mut self, id: &str, seq: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.open_code(id, window, cx);
        if let View::Code(view) = &mut self.view
            && view.id == id
        {
            view.jump = Some(Jump::to(seq));
            cx.notify();
        }
    }

    /// Light block `ix` of the open session for a moment, as a jump does once it lands, and keep it in view while the
    /// rows around it are measured: a prompt reached by a key (`code_nav.rs`). The caller scrolls to it first.
    pub(super) fn light_code_block(&mut self, ix: usize, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        view.jump = Some(Jump::lit(
            view.starts.get(ix).copied().unwrap_or_default(),
            ix as isize - view.shifted as isize,
        ));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            if let Err(error) = this.update(cx, |this, cx| {
                cx.notify();
                this.notify_code_view(cx);
            }) {
                log::debug!("the lit block's window closed before it dimmed: {error}");
            }
        })
        .detach();
    }

    /// The block lit by a jump, if `ix` is it.
    pub(super) fn jump_lit(&self, ix: usize) -> bool {
        let View::Code(view) = &self.view else {
            return false;
        };
        view.jump
            .as_ref()
            .and_then(Jump::shown)
            .is_some_and(|(anchor, _)| anchor + view.shifted as isize == ix as isize)
    }

    /// Move a jump on: read the page before while the event is above the transcript, then scroll to its block and
    /// light it. Runs at the start of a frame.
    pub(super) fn refresh_code_jump(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &mut self.view else { return };
        let Some(jump) = view.jump.as_mut() else { return };
        if let Some((anchor, since)) = jump.shown() {
            if since.elapsed() >= FLASH {
                view.jump = None;
                cx.notify();
            } else if let Ok(ix) = usize::try_from(anchor + view.shifted as isize)
                && jump.take_reveal()
            {
                view.list.scroll_to_reveal_item(ix);
                cx.notify();
            }
            return;
        }
        if !view.loaded {
            return;
        }
        if view.more && view.start.is_some_and(|start| jump.seq() < start) {
            if view.reading.is_none() && view.asked_before != view.start {
                let this = cx.entity().downgrade();
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| this.read_older_code(cx));
                });
            }
            return;
        }
        let Some(ix) = code::locate(&view.starts, jump.seq()) else {
            view.jump = None;
            return;
        };
        // A hit inside a completed sub-agent must open its ancestors before it can be revealed.
        if let Some(block) = view.blocks.get(ix) {
            for call in block.path() {
                view.open_agents.insert(call.clone(), true);
            }
        }
        view.list.remeasure_items(0..view.blocks.len());
        // A list following its end would snap back to it.
        view.list.pause_following_tail();
        view.list.scroll_to_reveal_item(ix);
        jump.light(ix as isize - view.shifted as isize);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }
}
