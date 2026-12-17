//! A bot's triggers on its Overview: read them, turn one on or off, save a changed one or a new one, and delete one.
//! Each answer replaces the trigger in the list read, so the page shows what Gateway kept. One write per bot runs at a
//! time; [`Bots::trigger_write`] has its state and the line a failure shows.

use gpui_kit::Context;
use nexus_client::bot_triggers::{self, BotTrigger, BotTriggerRequest};
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, Call, Load, WriteState};

impl Bots {
    /// Bot `id`'s triggers, in Gateway's order ([`Bots::load_triggers`]).
    pub fn triggers(&self, id: &str) -> &Load<Vec<BotTrigger>> {
        self.triggers.get(id).unwrap_or(&Load::Idle)
    }

    /// Bot `id`'s last trigger write.
    pub fn trigger_write(&self, id: &str) -> &WriteState {
        self.trigger_writes.get(id).unwrap_or(&WriteState::Idle)
    }

    /// Read bot `id`'s triggers.
    pub fn load_triggers(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(request) = self
            .gateway
            .as_ref()
            .map(|gateway| gateway.read(bot_triggers::triggers(id)))
        else {
            return;
        };
        self.triggers.entry(id.into()).or_default().start();
        let key = id.to_string();
        self.call(Call::Triggers(key.clone()), request, cx, move |this, answer, cx| {
            let triggers = answer.map(|value| bot_triggers::read_triggers(&value));
            this.triggers.entry(key.clone()).or_default().finish(triggers);
            cx.emit(BotsEvent::Triggers(key));
        });
        cx.notify();
    }

    /// Turn trigger `trigger` of bot `id` on or off. Its other settings go back as they are.
    pub fn set_trigger_enabled(&mut self, id: &str, trigger: &BotTrigger, enabled: bool, cx: &mut Context<Self>) {
        let mut request = trigger.request();
        request.enabled = Some(enabled);
        self.save_trigger(id, Some(&trigger.id), request, cx);
    }

    /// Save `request` on bot `id`: in place of trigger `trigger` (`PUT`), or as a new one (`POST`).
    pub fn save_trigger(
        &mut self,
        id: &str,
        trigger: Option<&str>,
        request: BotTriggerRequest,
        cx: &mut Context<Self>,
    ) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let (verb, path) = match trigger {
            Some(trigger) => (Verb::Put, bot_triggers::trigger(id, trigger)),
            None => (Verb::Post, bot_triggers::triggers(id)),
        };
        let body = serde_json::to_value(&request).ok();
        let call = gateway.write_keyed(verb, path, body, uuid::Uuid::new_v4().to_string());
        let key = id.to_string();
        self.trigger_writes.insert(key.clone(), WriteState::Sending);
        self.call(Call::TriggerWrite(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer.map(|value| bot_triggers::read_trigger(&value)) {
                Ok(Some(saved)) => {
                    this.put_trigger(&key, saved);
                    WriteState::Idle
                }
                Ok(None) => WriteState::Failed("Nexus answered with no trigger. Try again.".into()),
                Err(error) => WriteState::Failed(error),
            };
            this.trigger_writes.insert(key.clone(), state);
            cx.emit(BotsEvent::Triggers(key));
        });
        cx.notify();
    }

    /// Delete trigger `trigger` of bot `id`.
    pub fn delete_trigger(&mut self, id: &str, trigger: &str, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        let path = bot_triggers::trigger(id, trigger);
        let call = gateway.write_keyed(Verb::Delete, path, None, uuid::Uuid::new_v4().to_string());
        let (key, gone) = (id.to_string(), trigger.to_string());
        self.trigger_writes.insert(key.clone(), WriteState::Sending);
        self.call(Call::TriggerWrite(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer {
                Ok(_) => {
                    if let Some(Load::Ready(list)) = this.triggers.get_mut(&key) {
                        list.retain(|trigger| trigger.id != gone);
                    }
                    WriteState::Idle
                }
                Err(error) => WriteState::Failed(error),
            };
            this.trigger_writes.insert(key.clone(), state);
            cx.emit(BotsEvent::Triggers(key));
        });
        cx.notify();
    }

    /// Put `trigger` in bot `id`'s list in place of the one with its id, or add it.
    fn put_trigger(&mut self, id: &str, trigger: BotTrigger) {
        match self.triggers.entry(id.into()).or_default() {
            Load::Ready(list) => match list.iter_mut().find(|old| old.id == trigger.id) {
                Some(old) => *old = trigger,
                None => list.push(trigger),
            },
            list => *list = Load::Ready(vec![trigger]),
        }
    }
}
