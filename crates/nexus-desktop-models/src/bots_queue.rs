//! Taking back a message that waits for its bot: the X and Edit on the composer's queue, and "Take back" on a late
//! start. Part of [`Bots`]. Gateway has the last word: a run that started meanwhile goes on.

use gpui_kit::Context;
use nexus_client::Error;
use nexus_client::bot_work;
use nexus_client::bots::BotRunStatus;
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, Call, Load, WriteState};

impl Bots {
    /// Whether a waiting message can be taken back. False once Gateway answered that it has no such route.
    pub fn takes_back(&self) -> bool {
        !self.keeps_queued
    }

    /// Whether run `run` is being taken back now.
    pub fn taking_back(&self, run: &str) -> bool {
        self.calls.contains_key(&Call::TakeBack(run.to_string()))
    }

    /// Take back waiting run `run` of bot `id`. It ends with [`BotsEvent::TakenBack`], which carries the message when
    /// the person took it to `edit` it. When it cannot be taken back, the box says why ([`Bots::sending`]).
    pub fn take_back(&mut self, id: &str, run: &str, edit: bool, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone().filter(|_| !self.taking_back(run)) else {
            return;
        };
        let call = gateway.write_keyed(
            Verb::Post,
            bot_work::cancel_run(id, run),
            None,
            uuid::Uuid::new_v4().to_string(),
        );
        let (id, run) = (id.to_string(), run.to_string());
        self.call_detailed(Call::TakeBack(run.clone()), call, cx, move |this, answer, cx| {
            this.calls.remove(&Call::TakeBack(run.clone()));
            match answer {
                Ok(_) => {
                    let text = this.cancelled(&id, &run).filter(|_| edit);
                    cx.emit(BotsEvent::TakenBack { id: id.clone(), text });
                    this.load_runs(&id, cx);
                }
                Err(error) => {
                    let status = match &error {
                        Error::Core(error) => Some(error.status),
                        _ => None,
                    };
                    this.keeps_queued |= status.is_some_and(bot_work::not_served);
                    let line = match status {
                        Some(409) => "It already started, so it was not taken back.".into(),
                        Some(status) if bot_work::not_served(status) => {
                            "This message can't be taken back here.".to_string()
                        }
                        _ => error.to_string(),
                    };
                    this.sending.insert(id.clone(), WriteState::Failed(line));
                }
            }
            // The run may have moved on: show where it is now.
            this.open_chat(&id, cx);
            cx.emit(BotsEvent::Chat(id));
        });
        cx.notify();
    }

    /// Show run `run` as cancelled at once, and answer its message.
    fn cancelled(&mut self, id: &str, run: &str) -> Option<String> {
        let Some(Load::Ready(chat)) = self.chats.get_mut(id) else {
            return None;
        };
        let card = chat.cards.iter_mut().find(|card| card.run.id == run)?;
        card.run.status = BotRunStatus::Cancelled;
        card.message.clone()
    }
}
