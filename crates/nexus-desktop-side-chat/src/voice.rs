//! Voice mode in the side chat, as in a Code session (`session_voice.rs`): the Assistant's voice button before Send
//! opens the pane in the side chat's place, and each turn the person speaks goes out through the side chat's own send,
//! exactly as typed and sent with Enter. Nexus says the side agent's prose as it streams, within the brief's budget
//! (`voice/relay.rs`). Approvals and questions stay cards in the side chat: voice never answers them.
//!
//! The call belongs to the side chat that opened it, and ends when that side chat stops showing. Its end-of-call card
//! goes in the side chat's log as a typed event (`wb_voice_call`), and the log draws it at its place (`history.rs`).
use super::*;
use crate::palette::Palette;
use gpui_kit::prelude::*;
use nexus_desktop_voice::call::VoiceReply;
use nexus_desktop_voice::relay::{Relay, session_message};
use nexus_desktop_voice::{VoiceEvent, VoicePane};
use std::rc::Rc;

/// What the voice calls the side chat, where the rest of an answer is.
const PLACE: &str = "side chat";
/// What the call says when its message did not reach the side chat.
const UNSENT: &str = "The message didn't reach the side chat. Say it again.";

/// The side chat's voice call, if one is open or its card has yet to land.
#[derive(Default)]
pub(super) struct SideVoice {
    call: Option<SideCall>,
}

struct SideCall {
    pane: Entity<VoicePane>,
    /// The spoken turn waiting for the side agent's turn to end.
    relay: Option<Relay>,
    _subscription: Subscription,
}

/// Whether the side chat's composer shows the voice button: on a build with voice (macOS), signed in (a call spends
/// the account's AI usage), and while its composer can send. The side agent answers: no agent API is asked.
pub(super) fn offered(built: bool, signed_in: bool, can_send: bool) -> bool {
    built && signed_in && can_send
}

/// Why the side chat cannot take a spoken message now, if it cannot: it is not ready, a card waits for the person, or
/// the budget holds what is sent.
pub(super) fn refusal(ready: bool, card: bool, budget: Option<&str>) -> Option<String> {
    if !ready {
        return Some("The side chat isn't ready. Say it again in a moment.".into());
    }
    if card {
        return Some("The side chat waits for you to answer its card.".into());
    }
    budget.map(str::to_string)
}

impl SideChat {
    /// Whether its composer can send: it is ready, and no approval, question or secret waits.
    fn can_send(&self) -> bool {
        self.can_compose() && self.request.is_none() && self.secret_id.is_none()
    }

    /// The pane, while a call is open.
    pub(super) fn voice_pane(&self, cx: &App) -> Option<Entity<VoicePane>> {
        self.voice
            .call
            .as_ref()
            .filter(|call| !call.pane.read(cx).ended())
            .map(|call| call.pane.clone())
    }

    /// The voice button before Send, dimmed while the call is open. None where the composer cannot send, and until a
    /// workspace shows this side chat.
    pub(super) fn render_voice_button(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let host = self.host.as_ref().filter(|host| host.alive(cx))?;
        let signed_in = host.account_gateway(cx).is_some();
        if !offered(nexus_desktop_voice::speaker::BUILT, signed_in, self.can_send()) {
            return None;
        }
        let in_call = self.voice_pane(cx).is_some();
        Some(
            nexus_desktop_voice::pane::button("side-voice", in_call, p)
                .when(!in_call, |button| {
                    button.on_click(cx.listener(|this, _, window, cx| this.start_voice(window, cx)))
                })
                .into_any_element(),
        )
    }

    /// The pane in the side chat's place, under its head, while a call is open.
    pub(super) fn render_voice(&self, p: Palette, cx: &App) -> Option<AnyElement> {
        let pane = self.voice_pane(cx)?;
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(p.sidebar)
                .child(pane)
                .into_any_element(),
        )
    }

    /// The voice button: open the pane. The microphone is asked for only now.
    fn start_voice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gateway) = self.host.as_ref().and_then(|host| host.account_gateway(cx)) else {
            return;
        };
        let speaker = gateway.voice();
        let senses: Rc<dyn nexus_desktop_voice::pane::Senses> = Rc::new(gateway);
        self.start_voice_with(senses, speaker, window, cx);
    }

    /// [`SideChat::start_voice`] with its senses and voice given, for the tests.
    pub(super) fn start_voice_with(
        &mut self,
        senses: Rc<dyn nexus_desktop_voice::pane::Senses>,
        speaker: Box<dyn nexus_desktop_voice::speaker::Speaker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.voice_pane(cx).is_some() {
            return;
        }
        let pane = cx.new(|cx| VoicePane::for_place(senses, speaker, PLACE, window, cx));
        let subscription = cx.subscribe_in(&pane, window, |this: &mut SideChat, pane, event, window, cx| {
            this.on_voice_event(pane, event, window, cx)
        });
        self.voice.call = Some(SideCall {
            pane,
            relay: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn on_voice_event(
        &mut self,
        pane: &Entity<VoicePane>,
        event: &VoiceEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            VoiceEvent::Relay { turn, words } => self.relay_voice(pane, *turn, words, window, cx),
            // The card goes in the side chat's log; the log draws it once its read brings the event.
            VoiceEvent::Ended { summary, .. } => {
                if let Some(summary) = summary.clone() {
                    self.runs.voice_call(self.summary.id.clone(), summary.into());
                    self.wake_read();
                }
                if self.voice.call.as_ref().is_some_and(|call| &call.pane == pane) {
                    self.voice.call = None;
                    self.input.focus_handle(cx).focus(window, cx);
                }
            }
            VoiceEvent::SwitchToText => self.input.focus_handle(cx).focus(window, cx),
            VoiceEvent::Kept(_) => {}
        }
        cx.notify();
    }

    /// Send a spoken turn through the composer, as Enter sends what is typed (`send`). What was typed there (its
    /// text, files and stacked replies) waits aside meanwhile and comes back after, neither lost nor sent with it.
    fn relay_voice(
        &mut self,
        pane: &Entity<VoicePane>,
        turn: u64,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.voice.call.as_ref().is_some_and(|call| &call.pane == pane) {
            return;
        }
        let words = session_message(words);
        if words.is_empty() {
            return answer(pane, turn, problem(UNSENT.into()), cx);
        }
        let card = self.request.is_some() || self.secret_id.is_some();
        if let Some(why) = refusal(self.can_compose(), card, self.budget.as_deref()) {
            return answer(pane, turn, problem(why), cx);
        }
        // A turn talked over is no longer followed: the side agent still answers it, unspoken.
        if let Some(earlier) = self.voice.call.as_mut().and_then(|call| call.relay.take()) {
            answer(pane, earlier.turn, VoiceReply::unanswered(), cx);
        }
        let since = self.events.last().map_or(0, |event| event.seq);
        let typed = self.input.read(cx).value().to_string();
        let draft = std::mem::take(&mut self.draft);
        let replies = std::mem::take(&mut self.replies.stack);
        self.input
            .update(cx, |input, cx| input.set_value(words.clone(), window, cx));
        self.send(false, window, cx);
        let left = self.input.read(cx).value().trim() == words;
        self.input.update(cx, |input, cx| input.set_value(typed, window, cx));
        self.draft = draft;
        self.replies.stack = replies;
        let Some(call) = self.voice.call.as_mut() else { return };
        if left {
            return answer(pane, turn, problem(UNSENT.into()), cx);
        }
        call.relay = Some(Relay::in_place(turn, since, PLACE));
    }

    /// The log moved, or the text the side agent is still writing: the spoken turn hears its answer so far.
    pub(super) fn follow_voice(&mut self, cx: &mut App) {
        let Some(call) = self.voice.call.as_mut() else { return };
        let Some(relay) = call.relay.as_mut() else { return };
        let turn = relay.turn;
        let streaming = self.streamed.as_ref().map(|(text, _)| text.as_str());
        let Some(answer) = relay.follow(&self.blocks, streaming) else {
            return;
        };
        if answer.end.is_some() {
            call.relay = None;
        }
        call.pane.update(cx, |pane, cx| pane.relayed(turn, answer, cx));
    }

    /// A message the core did not take: a spoken turn waiting on it hears so, and the person can say it again.
    pub(super) fn voice_unsent(&mut self, cx: &mut App) {
        if let Some(call) = self.voice.call.as_mut()
            && let Some(relay) = call.relay.take()
        {
            answer(&call.pane, relay.turn, problem(UNSENT.into()), cx);
        }
    }

    /// The side chat stops showing: its call ends, and its card still lands. A turn still waiting is not waited for.
    pub(super) fn end_voice(&mut self, cx: &mut App) {
        let Some(call) = self.voice.call.as_mut() else { return };
        if call.pane.read(cx).ended() {
            return;
        }
        call.pane.update(cx, |pane, cx| pane.end(cx));
        if let Some(relay) = call.relay.take() {
            answer(&call.pane, relay.turn, VoiceReply::unanswered(), cx);
        }
    }

    /// Read the log at once, so the card shows without waiting for the next read.
    fn wake_read(&self) {
        if let Some(wake) = &self.wake {
            let _ = wake.unbounded_send(());
        }
    }
}

fn problem(text: String) -> VoiceReply {
    VoiceReply::Problem { text, offline: false }
}

fn answer(pane: &Entity<VoicePane>, turn: u64, reply: VoiceReply, cx: &mut App) {
    pane.update(cx, |pane, cx| pane.answered(turn, reply, cx));
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;
