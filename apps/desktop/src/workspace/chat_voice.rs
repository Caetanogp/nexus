//! Voice mode in the panel's chat (`crate::voice`): the Assistant's voice button, mark, captions and Mute · Type · End,
//! relaying to the panel's Gateway chat as a Code session's call relays to its agent (`session_voice.rs`). Each turn
//! the person speaks goes into the chat as their message, exactly as typed, and Nexus says its answer as it streams
//! (`voice::chat_relay`). The chat keeps the turns as text.
//!
//! The pane shows in place of the chat, between the panel's head and its foot (`panel_view.rs`). Esc or End leaves
//! voice; Esc again closes the panel. New chat, Move here, Settings and closing the panel end the call. When the call
//! ends, its end-of-call card shows under the chat's last message, as the Assistant's thread lands it. Gateway does
//! not keep the card: the panel keeps it for its next window (`panel::PanelState::voice_cards`).

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Auth, View, Workspace};
use crate::palette::Palette;
use crate::voice::call::VoiceReply;
use crate::voice::chat_relay::{ChatRelay, Line};
use crate::voice::relay::{CHAT, session_message};
use crate::voice::{VoiceEvent, VoicePane, VoiceSummary};

/// What the call says when its message did not go into the chat.
const UNSENT: &str = "The message didn't reach the chat. Say it again.";
/// What it says when a typed message is still being answered.
const BUSY: &str = "Nexus is still answering. Say it again in a moment.";

/// The panel's voice call, if any, and calls that ended until their card has landed. Held in `ChatTurns`.
#[derive(Default)]
pub(super) struct ChatVoice {
    call: Option<ChatCall>,
    ending: Vec<ChatCall>,
}

struct ChatCall {
    pane: Entity<VoicePane>,
    /// The spoken turn waiting for its answer, and the chat's turn that answers it.
    relay: Option<(ChatRelay, u64)>,
    _subscription: Subscription,
}

impl ChatVoice {
    /// The pane, while a call is open.
    pub(super) fn pane(&self, cx: &App) -> Option<Entity<VoicePane>> {
        self.call
            .as_ref()
            .filter(|call| !call.pane.read(cx).ended())
            .map(|call| call.pane.clone())
    }

    /// End the open call, if one is. Its pane closes; its card still lands. A turn still waiting for its answer is not
    /// waited for. True when a call was open.
    fn end(&mut self, cx: &mut App) -> bool {
        let open = self.pane(cx).is_some();
        if let Some(mut call) = self.call.take() {
            call.pane.update(cx, |pane, cx| pane.end(cx));
            if let Some((relay, _)) = call.relay.take() {
                answer(&call.pane, relay.turn, VoiceReply::unanswered(), cx);
            }
            self.ending.push(call);
        }
        open
    }

    /// Whether a spoken turn waits for its answer.
    pub(super) fn follows(&self) -> bool {
        self.call.as_ref().is_some_and(|call| call.relay.is_some())
    }

    /// The chat's messages moved: the spoken turn hears its answer so far. Its end comes with [`answer_ended`].
    pub(super) fn follow(&mut self, lines: &[Line], cx: &mut App) {
        let Some(call) = self.call.as_ref() else { return };
        let Some((relay, _)) = call.relay.as_ref() else {
            return;
        };
        let turn = relay.turn;
        let Some(mut answer) = relay.follow(lines, false) else {
            return;
        };
        answer.end = None;
        call.pane.update(cx, |pane, cx| pane.relayed(turn, answer, cx));
    }

    /// The call of `pane` landed its card: it goes. True when it was the open call.
    fn landed(&mut self, pane: &Entity<VoicePane>) -> bool {
        self.ending.retain(|call| &call.pane != pane);
        let open = self.call.as_ref().is_some_and(|call| &call.pane == pane);
        if open {
            self.call = None;
        }
        open
    }
}

fn answer(pane: &Entity<VoicePane>, turn: u64, reply: VoiceReply, cx: &mut App) {
    pane.update(cx, |pane, cx| pane.answered(turn, reply, cx));
}

fn problem(text: &str) -> VoiceReply {
    VoiceReply::Problem {
        text: text.into(),
        offline: false,
    }
}

/// Whether the panel's composer shows the voice button: on a build with voice (macOS), in the panel's chat, signed in
/// (a call spends the account's AI usage).
pub(super) fn available(ws: &Workspace) -> bool {
    crate::voice::speaker::BUILT
        && ws.panel
        && matches!(ws.view, View::Chat)
        && ws.panel_settings.is_none()
        && ws.account_gateway().is_some()
}

/// The pane, while a call is open in the panel.
pub(super) fn pane(ws: &Workspace, cx: &App) -> Option<Entity<VoicePane>> {
    ws.chat_turns.voice.pane(cx)
}

/// Whether the focus is in the open call's pane: then the pane takes its own keys.
pub(super) fn pane_focused(ws: &Workspace, window: &Window, cx: &App) -> bool {
    pane(ws, cx).is_some_and(|pane| pane.read(cx).contains_focus(window, cx))
}

/// The voice button before the send circle, dimmed while the call is open.
pub(super) fn button(ws: &Workspace, palette: Palette, cx: &mut Context<Workspace>) -> Stateful<Div> {
    let in_call = pane(ws, cx).is_some();
    crate::voice::pane::button("panel-voice", in_call, palette).when(!in_call, |button| {
        button.on_click(cx.listener(|this, _, window, cx| start(this, window, cx)))
    })
}

/// The voice button: open the pane in the panel's chat. The microphone is asked for only now.
pub(super) fn start(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(gateway) = ws.account_gateway() else {
        return;
    };
    let speaker = gateway.voice();
    let senses: Rc<dyn crate::voice::pane::Senses> = Rc::new(gateway);
    start_with(ws, senses, speaker, window, cx);
}

/// [`start`] with its senses and voice given, for the tests.
pub(super) fn start_with(
    ws: &mut Workspace,
    senses: Rc<dyn crate::voice::pane::Senses>,
    speaker: Box<dyn crate::voice::speaker::Speaker>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    if pane(ws, cx).is_some() {
        return;
    }
    // A call that still waits for its card is not dropped: its card lands where it belongs.
    ws.chat_turns.voice.end(cx);
    ws.cancel_dictation();
    let pane = cx.new(|cx| VoicePane::for_place(senses, speaker, CHAT, window, cx));
    let subscription = cx.subscribe_in(&pane, window, on_event);
    ws.chat_turns.voice.call = Some(ChatCall {
        pane,
        relay: None,
        _subscription: subscription,
    });
    cx.notify();
}

/// End the call (Esc outside the pane, New chat, Move here, Settings, closing the panel). True when one was open.
pub(super) fn end(ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) -> bool {
    if !ws.chat_turns.voice.end(cx) {
        return false;
    }
    ws.focus_composer(window, cx);
    cx.notify();
    true
}

fn on_event(
    ws: &mut Workspace,
    pane: &Entity<VoicePane>,
    event: &VoiceEvent,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match event {
        VoiceEvent::Relay { turn, words } => relay(ws, *turn, words, cx),
        VoiceEvent::Ended { summary, .. } => {
            if let Some(summary) = summary.clone() {
                land(ws, summary, cx);
            }
            if ws.chat_turns.voice.landed(pane) {
                ws.focus_composer(window, cx);
            }
        }
        VoiceEvent::SwitchToText => ws.focus_composer(window, cx),
        VoiceEvent::Kept(_) => {}
    }
    cx.notify();
}

/// Send a spoken turn into the chat, as the composer's Enter sends it. While a typed message is still answered, or the
/// account cannot send, the call says so and the person can say it again.
fn relay(ws: &mut Workspace, turn: u64, words: &str, cx: &mut Context<Workspace>) {
    let Some(pane) = ws.chat_turns.voice.call.as_ref().map(|call| call.pane.clone()) else {
        return;
    };
    let words = session_message(words);
    let since = ws.open_chat.entries(cx).len();
    let reply = if !matches!(ws.view, View::Chat) || !matches!(ws.auth, Auth::SignedIn) {
        Some(UNSENT)
    } else if ws.chat_busy() {
        Some(BUSY)
    } else if ws.hold_for_limit(cx) {
        // The limit's line over the composer says why; the call says it in short.
        Some("Your usage limit is reached. The chat says what to do.")
    } else if !ws.try_ask(words, Default::default(), cx) {
        Some(UNSENT)
    } else {
        None
    };
    match reply {
        Some(text) => answer(&pane, turn, problem(text), cx),
        None => {
            let asked = ws.chat_turns.turn;
            if let Some(call) = ws.chat_turns.voice.call.as_mut() {
                call.relay = Some((ChatRelay::panel(turn, since), asked));
            }
        }
    }
}

/// The chat's answer to `asked` ended (answered, failed or stopped): a spoken turn waiting on it hears the rest of it,
/// and how it ended.
pub(super) fn answer_ended(ws: &mut Workspace, asked: u64, cx: &mut App) {
    let Some(call) = ws.chat_turns.voice.call.as_mut() else {
        return;
    };
    let Some((relay, _)) = call.relay.take_if(|(_, waiting)| *waiting == asked) else {
        return;
    };
    let pane = call.pane.clone();
    let owned: Vec<(bool, String, bool, Option<String>)> = ws
        .open_chat
        .entries(cx)
        .iter()
        .map(|entry| {
            (
                entry.role == crate::model::Role::User,
                entry.streamed.to_string(),
                entry.stopped,
                entry.error.as_deref().map(String::from),
            )
        })
        .collect();
    let lines: Vec<Line> = owned
        .iter()
        .map(|(user, text, stopped, error)| Line {
            user: *user,
            text,
            streaming: false,
            stopped: *stopped,
            error: error.as_deref(),
        })
        .collect();
    // Messages reloaded since the send are read from the chat's last question.
    let last_asked = lines.iter().rposition(|line| line.user).unwrap_or_default();
    let ended = relay
        .follow(&lines, true)
        .or_else(|| ChatRelay::panel(relay.turn, last_asked).follow(&lines, true));
    match ended {
        Some(answer) => pane.update(cx, |pane, cx| pane.relayed(relay.turn, answer, cx)),
        None => answer(&pane, relay.turn, VoiceReply::unanswered(), cx),
    }
}

/// The call's card goes under the chat's last message, and the panel keeps it for its next window.
fn land(ws: &mut Workspace, summary: VoiceSummary, cx: &mut App) {
    let Some(after) = ws.open_chat.entries(cx).len().checked_sub(1) else {
        eprintln!("nexus-desktop-gpui: voice: the chat has no message for the call's card");
        return;
    };
    let card = summary.clone();
    ws.open_chat
        .edit_entries(cx, |entries, _| entries[after].voice = Some(Box::new(card)));
    if let Some(chat) = ws.open_chat.head(cx).id().map(String::from)
        && crate::windows::running(cx)
    {
        crate::windows::panel_state(cx).keep_voice_card(chat, after, summary);
    }
}

/// The panel opened `chat`: the cards of the calls held in it go back under their messages.
pub(super) fn restore_cards(ws: &mut Workspace, chat: &str, cx: &mut App) {
    if !ws.panel || !crate::windows::running(cx) {
        return;
    }
    let cards: Vec<(usize, VoiceSummary)> = crate::windows::panel_state(cx)
        .voice_cards(chat)
        .map(|card| (card.after, card.summary.clone()))
        .collect();
    ws.open_chat.edit_entries(cx, |entries, _| {
        for (after, summary) in cards {
            if let Some(entry) = entries.get_mut(after) {
                entry.voice = Some(Box::new(summary));
            }
        }
    });
}

#[cfg(test)]
#[path = "chat_voice_tests.rs"]
mod tests;
