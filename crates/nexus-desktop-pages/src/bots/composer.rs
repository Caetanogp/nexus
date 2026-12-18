//! The bot page's message box: the session composer's box, line, buttons and text keys (`composer_parts.rs`,
//! `text_keys.rs`). It has the session's mic, Stop and Send; while a run works, Send queues, as a session's does
//! while a turn runs. Gateway takes a text and nothing else, so there is no "+", "@" or "/" menu.

use std::rc::Rc;

use gpui_kit::component::input::{Enter, InputEvent, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::Bot;
use nexus_desktop_composer::{strip, text_keys};
use nexus_desktop_models::bots::compose::{self, Composing, composing};
use nexus_desktop_models::bots::runs::can_stop;
use nexus_desktop_models::bots::{Load, WriteState};
use nexus_desktop_models::prompt_history::Walk;
use nexus_desktop_ui::composer_parts::{
    ComposerBody, composer_body, composer_frame, composer_note_line, composer_shell, send_circle, stop_ring,
    toolbar_slot,
};
use nexus_desktop_ui::tooltip::Tip as _;
use nexus_desktop_voice::mic_view::{MicActions, MicLook, disabled_mic, render_mic};

use super::BotPage;
use crate::motion;
use crate::palette::Palette;

/// The window's dictation as the bot's box shows it: the session editor's mic, writing into the box.
pub enum BotMic {
    /// The account cannot dictate: the mic is crossed out and its hover says why.
    Off(&'static str),
    On(MicLook, MicActions),
}

/// The models an agent lists, as the session's model panel lists them.
pub type Catalog = Rc<dyn Fn(nexus_workbench::event::SessionAgent, &App) -> Vec<nexus_workbench::agent_models::Model>>;

/// What the message box and its strip read from the window that shows the page.
#[derive(Clone)]
pub struct ComposerLinks {
    /// The dictation into this textarea. None while the window is gone.
    pub mic: Rc<dyn Fn(&Entity<TextareaState>, &App) -> Option<BotMic>>,
    /// The model chip's catalog (`model_panel.rs`).
    pub catalog: Catalog,
    /// The stash (`stash.rs`).
    pub stash: super::stash::StashLinks,
}

/// The box's placeholder: a run at work or waiting takes the next message after it.
pub(super) fn placeholder(name: &str, queues: bool) -> String {
    if queues {
        "Enter queues for after this run".to_string()
    } else {
        format!("Message {name}")
    }
}

/// The message box's state, made on the page's first draw (an input needs the window).
pub(super) struct BotComposer {
    pub(super) input: Entity<TextareaState>,
    /// The one-line box has stacked (`composer_parts::ComposerBody`).
    stacked: std::rc::Rc<std::cell::Cell<bool>>,
    /// Where Up and Down are in the sent messages.
    walk: Option<Walk>,
    /// The text on its way: the box empties once it lands, unless the person wrote something else meanwhile.
    sent: Option<String>,
    /// It landed: the next draw empties the box.
    landed: bool,
    /// A waiting message taken back to edit: the next draw puts it in the box.
    again: Option<String>,
    /// The placeholder the box shows.
    placeholder: String,
    _events: Subscription,
}

impl BotComposer {
    fn new(placeholder: String, window: &mut Window, cx: &mut Context<BotPage>) -> Self {
        let shown = placeholder.clone();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(shown)
                .submit_on_enter(true)
                .auto_grow(1, 10)
        });
        let events = cx.subscribe(&input, |this: &mut BotPage, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send(cx),
            InputEvent::Change => {
                // A failed line, of a send or of a model pick, goes once the person edits the message.
                let id = this.id.clone();
                this.bots.update(cx, |bots, cx| {
                    bots.clear_sending(&id, cx);
                    bots.clear_picking(&id, cx);
                });
                cx.notify();
            }
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        });
        Self {
            input,
            stacked: Default::default(),
            walk: None,
            sent: None,
            landed: false,
            again: None,
            placeholder,
            _events: events,
        }
    }
}

impl BotPage {
    /// Where the message box reads the window's dictation.
    pub fn set_composer_links(&mut self, links: ComposerLinks, cx: &mut Context<Self>) {
        self.composer_links = Some(links);
        cx.notify();
    }

    /// The message box's text.
    pub fn draft(&self, cx: &App) -> String {
        self.composer
            .as_ref()
            .map(|composer| composer.input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// What the message box can do now. Nothing while the bot is not known.
    pub(super) fn composing(&self, cx: &App) -> Composing {
        let bots = self.bots.read(cx);
        bots.bot(&self.id)
            .map(|bot| composing(bot, bots.chat(&self.id).ready(), bots.sending(&self.id)))
            .unwrap_or_default()
    }

    /// Send what the box holds: Enter, Send or Queue. A message that does not check out shows its line in the box.
    pub fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.draft(cx);
        if text.trim().is_empty() || !self.composing(cx).ready {
            return;
        }
        let id = self.id.clone();
        let sent = self.bots.update(cx, |bots, cx| bots.send(&id, &text, cx));
        let on_its_way = sent.is_ok() && *self.bots.read(cx).sending(&id) == WriteState::Sending;
        if let Some(composer) = &mut self.composer {
            composer.sent = on_its_way.then_some(text);
            composer.walk = None;
        }
        cx.notify();
    }

    /// The chat changed: a message that landed leaves the box empty, and one that failed stays in it. Emptying needs
    /// the window, so it waits for the next draw.
    pub(super) fn follow_send(&mut self, cx: &App) {
        let state = self.bots.read(cx).sending(&self.id).clone();
        let Some(composer) = self.composer.as_mut().filter(|composer| composer.sent.is_some()) else {
            return;
        };
        match state {
            WriteState::Sending => {}
            WriteState::Idle => composer.landed = true,
            WriteState::Failed(_) => composer.sent = None,
        }
    }

    /// Make the box on the first draw, with the caret in it, and empty it once a message landed.
    pub(super) fn sync_composer(&mut self, bot: &Bot, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = placeholder(&bot.name, self.composing(cx).queues);
        if self.composer.is_none() {
            let composer = BotComposer::new(wanted.clone(), window, cx);
            composer.input.focus_handle(cx).focus(window, cx);
            self.composer = Some(composer);
        }
        let Some(composer) = self.composer.as_mut() else {
            return;
        };
        if composer.placeholder != wanted {
            composer.placeholder = wanted.clone();
            composer
                .input
                .update(cx, |input, cx| input.set_placeholder(wanted, window, cx));
        }
        if composer.landed {
            composer.landed = false;
            let sent = composer.sent.take();
            if sent.as_deref() == Some(composer.input.read(cx).value().as_ref()) {
                composer.input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        if let Some(again) = composer.again.take() {
            let text = before(&again, composer.input.read(cx).value().as_ref());
            composer.input.update(cx, |input, cx| input.set_value(text, window, cx));
            composer.input.focus_handle(cx).focus(window, cx);
        }
    }

    /// Put a message taken back into the box. It needs the window, so it waits for the next draw.
    pub(super) fn edit_again(&mut self, text: String) {
        if let Some(composer) = &mut self.composer {
            composer.again = Some(text);
        }
    }

    /// The run at work that Stop ends, and whether it is being stopped.
    fn stoppable(&self, cx: &App) -> Option<(String, bool)> {
        let bots = self.bots.read(cx);
        let cards = &bots.chat(&self.id).ready()?.cards;
        let card = cards.iter().find(|card| can_stop(card, bots.run_log(&card.run.id)))?;
        Some((card.run.id.clone(), *bots.stopping(&card.run.id) == WriteState::Sending))
    }

    /// Why the last stop of a run still at work failed.
    fn stop_failed(&self, cx: &App) -> Option<SharedString> {
        let bots = self.bots.read(cx);
        let (run, _) = self.stoppable(cx)?;
        match bots.stopping(&run) {
            WriteState::Failed(line) => Some(line.clone().into()),
            _ => None,
        }
    }

    fn render_stop(&self, stopping: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        stop_ring(
            "bot-chat-stop",
            palette.working(),
            cx.reduce_motion() || stopping,
            None,
            palette,
        )
        .debug_selector(|| "bot-chat-stop".into())
        .tip_icon("Stop")
        .when(stopping, |button| button.opacity(0.5))
        .when(!stopping, |button| {
            button.on_click(cx.listener(|this, _, _, cx| {
                let Some((run, _)) = this.stoppable(cx) else {
                    return;
                };
                let id = this.id.clone();
                this.bots.update(cx, |bots, cx| bots.stop_run(&id, &run, cx));
            }))
        })
        .into_any_element()
    }

    /// Up (`down` false) or Down: the next message the person sent this bot, when the walk applies.
    fn recall_sent(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let entries = match self.bots.read(cx).chat(&self.id) {
            Load::Ready(chat) => compose::sent(&chat.cards),
            _ => return false,
        };
        let Some(composer) = &mut self.composer else {
            return false;
        };
        text_keys::recall(&composer.input, down, &entries, &mut composer.walk, window, cx)
    }

    pub(super) fn render_composer(&self, palette: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(composer) = &self.composer else {
            return div().into_any_element();
        };
        let input = composer.input.clone();
        let state = self.composing(cx);
        let has_text = !input.read(cx).value().trim().is_empty();
        let enabled = state.ready && has_text;
        let minimal = crate::paths::minimal_composer();
        let bots = self.bots.read(cx);
        let note: Option<SharedString> = match (bots.sending(&self.id), bots.picking(&self.id)) {
            (WriteState::Failed(line), _) | (_, WriteState::Failed(line)) => Some(line.clone().into()),
            // While a pause holds messages, the queue over the box says so.
            _ => self.stop_failed(cx).or_else(|| {
                let blocked = state.blocked.filter(|_| self.queued(cx).is_empty());
                blocked.map(SharedString::from)
            }),
        };
        let stop = self.stoppable(cx);

        // While a run is queued or at work, Send queues, as a session's does while a turn runs.
        let send = send_circle("bot-chat-send", enabled, palette)
            .debug_selector(|| "bot-chat-send".into())
            .aria_label(if state.queues { "Queue" } else { "Send" })
            .when_some(state.blocked, |send, why| send.tip_disabled(why))
            .on_click(cx.listener(|this, _, _, cx| this.send(cx)));
        let send_shown = if minimal {
            strip::send_shown(has_text, state.queues, true, enabled, false)
        } else {
            !state.queues || enabled
        };
        let mic = self
            .composer_links
            .as_ref()
            .and_then(|links| (links.mic)(&input, cx))
            .map(|mic| match mic {
                BotMic::Off(reason) => disabled_mic(reason, palette),
                BotMic::On(look, actions) => render_mic(&look, &actions, palette, cx),
            });
        let body = ComposerBody {
            textarea: Textarea::new(&input).appearance(false).bordered(false),
            empty: !has_text,
            stacked: composer.stacked.clone(),
            attach: None,
            chips: None,
            tools: mic
                .into_iter()
                .chain([
                    toolbar_slot(
                        "bot-stop-slot",
                        stop.is_some(),
                        self.render_stop(stop.is_some_and(|(_, stopping)| stopping), palette, cx),
                    )
                    .into_any_element(),
                    toolbar_slot("bot-send-slot", send_shown, send).into_any_element(),
                ])
                .collect(),
        };
        let shell = composer_shell(false, palette)
            .debug_selector(|| "bot-chat-box".into())
            .children(composer_body(minimal, body));
        // The note sits over the box, outside its ring, as the session's (`composer_note_line`).
        let note = motion::reveal(
            "bot-composer-note",
            note.is_some(),
            note.map(|note| composer_note_line(note, None::<AnyElement>, palette).into_any_element()),
        );
        let focused = input.focus_handle(cx).contains_focused(window, cx);
        let frame = composer_frame(shell, focused, palette)
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.recall_sent(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.recall_sent(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                let input = this.composer.as_ref().map(|composer| composer.input.clone());
                if action.shift
                    && !action.secondary
                    && input.is_some_and(|input| text_keys::markdown_newline(&input, window, cx))
                {
                    cx.stop_propagation();
                }
            }));
        v_flex().w_full().child(note).child(frame).into_any_element()
    }
}

/// `again` before what the box holds, so a draft is not lost.
fn before(again: &str, draft: &str) -> String {
    if draft.trim().is_empty() {
        again.to_string()
    } else {
        format!("{again}\n\n{draft}")
    }
}

#[cfg(test)]
#[path = "composer_tests.rs"]
mod tests;
