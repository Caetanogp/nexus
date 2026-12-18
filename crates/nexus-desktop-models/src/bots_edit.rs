//! Rename and delete a bot, for its "…" menu (`bots_menu.rs`). Part of [`Bots`].
//!
//! A rename's answered bot replaces it in the list. A delete takes the bot out of the list, with what was read for
//! it, and ends with [`BotsEvent::Deleted`] or [`BotsEvent::DeleteFailed`]. Gateway answers 404 for a bot deleted
//! already, which counts as deleted.

use gpui_kit::Context;
use nexus_client::bot_work::UpdateBotRequest;
use nexus_client::bots::{self, Bot, BotPays};
use nexus_client::error::Error;
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, Call, Load, WriteState};

impl Bots {
    /// Bot `id`'s last rename.
    pub fn renaming(&self, id: &str) -> &WriteState {
        self.renaming.get(id).unwrap_or(&WriteState::Idle)
    }

    /// Bot `id`'s delete.
    pub fn deleting(&self, id: &str) -> &WriteState {
        self.deleting.get(id).unwrap_or(&WriteState::Idle)
    }

    /// Rename bot `id` to `name` (checked with `bots_menu::new_name`). Ends with [`BotsEvent::Updated`].
    pub fn rename(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let body = UpdateBotRequest {
            name: Some(name),
            ..Default::default()
        };
        let body = serde_json::to_value(&body).ok();
        let call = gateway.write_keyed(Verb::Patch, bots::one(id), body, uuid::Uuid::new_v4().to_string());
        let key = id.to_string();
        self.renaming.insert(key.clone(), WriteState::Sending);
        self.call(Call::Rename(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer.map(|value| bots::read_bot(&value)) {
                Ok(Some(bot)) => {
                    this.put(bot);
                    WriteState::Idle
                }
                Ok(None) => WriteState::Failed("Nexus answered with no bot. Try again.".into()),
                Err(error) => WriteState::Failed(error),
            };
            this.renaming.insert(key.clone(), state);
            cx.emit(BotsEvent::Updated(key));
        });
        cx.notify();
    }

    /// Change who pays for bot `id`: every run from now on, its schedules and waiting messages too. The run at work
    /// keeps its payer. A refusal shows as [`Bots::saving`]. Ends with [`BotsEvent::Updated`].
    pub fn set_pays(&mut self, id: &str, pays: BotPays, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let body = UpdateBotRequest {
            pays: Some(pays),
            ..Default::default()
        };
        let body = serde_json::to_value(&body).ok();
        let call = gateway.write_keyed(Verb::Patch, bots::one(id), body, uuid::Uuid::new_v4().to_string());
        let key = id.to_string();
        self.saving.insert(key.clone(), WriteState::Sending);
        self.call(Call::Save(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer.map(|value| bots::read_bot(&value)) {
                Ok(Some(bot)) => {
                    this.put(bot);
                    WriteState::Idle
                }
                Ok(None) => WriteState::Failed("Nexus answered with no bot. Try again.".into()),
                Err(error) => WriteState::Failed(error),
            };
            this.saving.insert(key.clone(), state);
            cx.emit(BotsEvent::Updated(key));
        });
        cx.notify();
    }

    /// Delete bot `id`. The bot stays in the list until Gateway answers.
    pub fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let call = gateway.write_keyed(Verb::Delete, bots::one(id), None, uuid::Uuid::new_v4().to_string());
        let key = id.to_string();
        self.deleting.insert(key.clone(), WriteState::Sending);
        self.call_detailed(
            Call::Delete(key.clone()),
            call,
            cx,
            move |this, answer, cx| match deleted(answer) {
                Ok(()) => {
                    let name = this.forget(&key).map(|bot| bot.name).unwrap_or_default();
                    cx.emit(BotsEvent::Deleted { id: key, name });
                }
                Err(error) => {
                    this.deleting.insert(key.clone(), WriteState::Failed(error.clone()));
                    cx.emit(BotsEvent::DeleteFailed { id: key, error });
                }
            },
        );
        cx.notify();
    }

    /// Take bot `id` out of the list, with everything read or sent for it. Its calls still running land in maps nobody
    /// reads, and go with the next organization. Returns the bot that left, if it was listed.
    fn forget(&mut self, id: &str) -> Option<Bot> {
        let gone = match &mut self.list {
            Load::Ready(list) => list.iter().position(|bot| bot.id == id).map(|at| list.remove(at)),
            _ => None,
        };
        self.runs.remove(id);
        self.memory.remove(id);
        self.chats.remove(id);
        self.toggling.remove(id);
        self.saving.remove(id);
        self.picking.remove(id);
        self.model_marks.remove(id);
        self.sending.remove(id);
        self.renaming.remove(id);
        self.deleting.remove(id);
        gone
    }
}

/// A delete's answer: done, or the line to show. A 404 means the bot is gone already.
fn deleted(answer: nexus_client::Result<serde_json::Value>) -> Result<(), String> {
    match answer {
        Ok(_) => Ok(()),
        Err(Error::Core(error)) if error.status == 404 => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
