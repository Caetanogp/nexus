//! A bot's chat (canvas 03 "A bot's chat"): the one session a person has with a bot other than Nexus, its run cards,
//! and the message box. Part of [`Bots`]: the bot page's Chat tab reads [`Bots::chat`] after [`Bots::open_chat`] and
//! sends with [`Bots::send`].
//!
//! Opening asks Gateway for the bot's session (`POST .../sessions` answers the one there is, or makes it), then reads
//! it with its cards. A message answers its run's card at once; while a card is queued or running the chat reads the
//! session again every few seconds, and reads the bot's runs when one ends, so the sidebar's dot follows. A read that
//! fails keeps the cards on screen and is tried again a little later.

use std::time::Duration;

use gpui_kit::Context;
use nexus_client::bot_sessions::{self, BotSession, RunCard};
use nexus_client::bots::BotRunStatus;
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, Call, Load, WriteState};

/// How long the chat waits before it reads a live session again.
pub const FOLLOW_EVERY: Duration = Duration::from_secs(3);

/// How long the chat waits after a read of a live session that failed.
pub const RETRY_EVERY: Duration = Duration::from_secs(15);

/// The longest message Gateway takes, in characters (its `MAX_PROMPT`). The box refuses more before anything is sent.
pub const MESSAGE_MAX: usize = 4_000;

/// One bot's chat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chat {
    pub session: BotSession,
    /// Newest first, as Gateway answers.
    pub cards: Vec<RunCard>,
}

impl Chat {
    /// A card still queued or running: the chat keeps reading.
    pub fn live(&self) -> bool {
        self.cards.iter().any(|card| live(card.run.status))
    }

    /// Put `card` in place of the one with its run, or first.
    fn put(&mut self, card: RunCard) {
        match self.cards.iter_mut().find(|old| old.run.id == card.run.id) {
            Some(old) => *old = card,
            None => self.cards.insert(0, card),
        }
    }
}

/// A run that has not ended.
pub fn live(status: BotRunStatus) -> bool {
    matches!(status, BotRunStatus::Queued | BotRunStatus::Running)
}

/// What a message would send: its trimmed text, or the line to show instead.
pub fn message(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Write a message first.");
    }
    if text.chars().count() > MESSAGE_MAX {
        return Err("That message is too long. Keep it to 4,000 characters.");
    }
    Ok(text.to_string())
}

impl Bots {
    /// Bot `id`'s chat ([`Bots::open_chat`]).
    pub fn chat(&self, id: &str) -> &Load<Chat> {
        self.chats.get(id).unwrap_or(&Load::Idle)
    }

    /// Bot `id`'s last message send.
    pub fn sending(&self, id: &str) -> &WriteState {
        self.sending.get(id).unwrap_or(&WriteState::Idle)
    }

    /// Forget bot `id`'s failed send: the person is editing the message.
    pub fn clear_sending(&mut self, id: &str, cx: &mut Context<Self>) {
        if matches!(self.sending.get(id), Some(WriteState::Failed(_))) {
            self.sending.remove(id);
            cx.notify();
        }
    }

    /// Open bot `id`'s chat: its one session, then the session's cards. Again on a chat already read, it reads the
    /// cards again.
    pub fn open_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        if let Some(session) = self.chat(id).ready().map(|chat| chat.session.id.clone()) {
            self.read_chat(id, &session, cx);
            return;
        }
        self.chats.entry(id.into()).or_default().start();
        let key = id.to_string();
        let open = gateway.write_keyed(
            Verb::Post,
            bot_sessions::sessions(id),
            None,
            uuid::Uuid::new_v4().to_string(),
        );
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            let answer = match open.await {
                Ok(value) => match bot_sessions::read_session(&value) {
                    Some(session) => {
                        let detail = gateway.read(bot_sessions::session(&key, &session.id)).await;
                        detail
                            .map(|value| Chat {
                                cards: bot_sessions::read_detail(&value).runs,
                                session,
                            })
                            .map_err(|error| error.to_string())
                    }
                    None => Err("Nexus answered with no chat. Try again.".to_string()),
                },
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                if this.org != org {
                    return;
                }
                this.chats.entry(key.clone()).or_default().finish(answer);
                cx.emit(BotsEvent::Chat(key.clone()));
                this.follow(&key, FOLLOW_EVERY, cx);
                cx.notify();
            });
        });
        self.calls.insert(Call::Chat(id.to_string()), task);
        cx.notify();
    }

    /// Send `text` to bot `id`. A message that does not check out fails at once with its line; with no chat open
    /// yet nothing is sent.
    pub fn send(&mut self, id: &str, text: &str, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let text = match message(text) {
            Ok(text) => text,
            Err(line) => {
                self.sending.insert(id.into(), WriteState::Failed(line.into()));
                cx.notify();
                return Err(line);
            }
        };
        let Some(session) = self.chat(id).ready().map(|chat| chat.session.id.clone()) else {
            return Ok(());
        };
        let Some(gateway) = self.gateway.clone() else {
            return Ok(());
        };
        let call = gateway.write_keyed(
            Verb::Post,
            bot_sessions::messages(id, &session),
            Some(bot_sessions::message_body(&text)),
            uuid::Uuid::new_v4().to_string(),
        );
        let key = id.to_string();
        self.sending.insert(key.clone(), WriteState::Sending);
        self.call(Call::Send(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer.map(|value| bot_sessions::read_card(&value)) {
                Ok(Some(card)) => {
                    if let Some(Load::Ready(chat)) = this.chats.get_mut(&key) {
                        chat.put(card);
                    }
                    this.load_runs(&key, cx);
                    this.follow(&key, FOLLOW_EVERY, cx);
                    WriteState::Idle
                }
                Ok(None) => WriteState::Failed("Nexus answered with no run. Try again.".into()),
                Err(error) => WriteState::Failed(error),
            };
            this.sending.insert(key.clone(), state);
            cx.emit(BotsEvent::Chat(key));
        });
        cx.notify();
        Ok(())
    }

    /// Read bot `id`'s session `session` with its cards. A failure keeps the cards on screen, and a live one
    /// is read again after [`RETRY_EVERY`].
    fn read_chat(&mut self, id: &str, session: &str, cx: &mut Context<Self>) {
        let Some(request) = self
            .gateway
            .as_ref()
            .map(|gateway| gateway.read(bot_sessions::session(id, session)))
        else {
            return;
        };
        let key = id.to_string();
        self.call(Call::Chat(key.clone()), request, cx, move |this, answer, cx| {
            let Ok(value) = answer else {
                // One failed read must not freeze a live card on its last state.
                this.follow(&key, RETRY_EVERY, cx);
                return;
            };
            let cards = bot_sessions::read_detail(&value).runs;
            let Some(Load::Ready(chat)) = this.chats.get_mut(&key) else {
                return;
            };
            let was_live = chat.live();
            chat.cards = cards;
            let ended = was_live && !chat.live();
            if ended {
                this.load_runs(&key, cx);
            }
            cx.emit(BotsEvent::Chat(key.clone()));
            this.follow(&key, FOLLOW_EVERY, cx);
        });
    }

    /// While bot `id`'s chat has a live card, read it again after `wait`. One wait at a time per bot.
    fn follow(&mut self, id: &str, wait: Duration, cx: &mut Context<Self>) {
        let Some(session) = self
            .chat(id)
            .ready()
            .filter(|chat| chat.live())
            .map(|chat| chat.session.id.clone())
        else {
            self.calls.remove(&Call::Follow(id.to_string()));
            return;
        };
        let call = Call::Follow(id.to_string());
        if self.calls.contains_key(&call) {
            return;
        }
        let key = id.to_string();
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.calls.remove(&Call::Follow(key.clone()));
                if this.org == org {
                    this.read_chat(&key, &session, cx);
                }
            });
        });
        self.calls.insert(call, task);
    }
}
