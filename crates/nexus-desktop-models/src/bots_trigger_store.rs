//! A bot's triggers on its Overview: read them, turn one on or off, save a changed one or a new one, and delete one.
//! Each answer replaces the trigger in the list read, so the page shows what Gateway kept. One write per bot runs at a
//! time; [`Bots::trigger_write`] has its state and the line a failure shows.
//!
//! A GitHub trigger on several repositories is several Gateway triggers shown as one row
//! ([`crate::bot_github::groups`]): its switch and its Delete write them all, in one call ([`Bots::write_triggers`]).
//! The first read of a bot's triggers rewrites its GitHub triggers saved in the old shape, once
//! ([`crate::bot_github::upgrade`]).

use gpui_kit::Context;
use nexus_client::bot_triggers::{self, BotTrigger, BotTriggerRequest};
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, Call, Load, WriteState};
use crate::bot_github::{Upgrade, upgrade};

/// One write of [`Bots::write_triggers`].
#[derive(Debug, Clone, PartialEq)]
pub enum TriggerWrite {
    /// Replace trigger `.0`.
    Put(String, BotTriggerRequest),
    /// Add a trigger.
    Post(BotTriggerRequest),
    /// Delete trigger `.0`.
    Delete(String),
}

/// What a write left: the trigger saved, or the one deleted.
enum Done {
    Saved(Box<BotTrigger>),
    Gone(String),
}

impl Bots {
    /// Bot `id`'s triggers, in Gateway's order ([`Bots::load_triggers`]).
    pub fn triggers(&self, id: &str) -> &Load<Vec<BotTrigger>> {
        self.triggers.get(id).unwrap_or(&Load::Idle)
    }

    /// Bot `id`'s last trigger write.
    pub fn trigger_write(&self, id: &str) -> &WriteState {
        self.trigger_writes.get(id).unwrap_or(&WriteState::Idle)
    }

    /// Read bot `id`'s triggers. The first read rewrites the ones saved in the old GitHub shape.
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
            cx.emit(BotsEvent::Triggers(key.clone()));
            this.upgrade_triggers(&key, cx);
        });
        cx.notify();
    }

    /// Rewrite bot `id`'s GitHub triggers saved in the old shape, once per bot: each in its place, and one more per
    /// extra repository it named.
    fn upgrade_triggers(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(list) = self.triggers.get(id).and_then(Load::ready) else {
            return;
        };
        if self.upgraded.contains(id) {
            return;
        }
        let mut writes = Vec::new();
        for trigger in list {
            if let Some(Upgrade::Rewrite(requests)) = upgrade(trigger) {
                let mut requests = requests.into_iter();
                if let Some(first) = requests.next() {
                    writes.push(TriggerWrite::Put(trigger.id.clone(), first));
                }
                writes.extend(requests.map(TriggerWrite::Post));
            }
        }
        self.upgraded.insert(id.to_string());
        if !writes.is_empty() {
            self.write_triggers(id, writes, cx);
        }
    }

    /// Turn trigger `trigger` of bot `id` on or off. Its other settings go back as they are.
    pub fn set_trigger_enabled(&mut self, id: &str, trigger: &BotTrigger, enabled: bool, cx: &mut Context<Self>) {
        self.set_triggers_enabled(id, std::slice::from_ref(trigger), enabled, cx);
    }

    /// Turn the triggers of one row of bot `id` on or off, each with its other settings as they are.
    pub fn set_triggers_enabled(&mut self, id: &str, triggers: &[BotTrigger], enabled: bool, cx: &mut Context<Self>) {
        let writes = triggers
            .iter()
            .map(|trigger| {
                let mut request = trigger.request();
                request.enabled = Some(enabled);
                TriggerWrite::Put(trigger.id.clone(), request)
            })
            .collect();
        self.write_triggers(id, writes, cx);
    }

    /// Save `request` on bot `id`: in place of trigger `trigger` (`PUT`), or as a new one (`POST`).
    pub fn save_trigger(
        &mut self,
        id: &str,
        trigger: Option<&str>,
        request: BotTriggerRequest,
        cx: &mut Context<Self>,
    ) {
        let write = match trigger {
            Some(trigger) => TriggerWrite::Put(trigger.into(), request),
            None => TriggerWrite::Post(request),
        };
        self.write_triggers(id, vec![write], cx);
    }

    /// Delete trigger `trigger` of bot `id`.
    pub fn delete_trigger(&mut self, id: &str, trigger: &str, cx: &mut Context<Self>) {
        self.delete_triggers(id, &[trigger.to_string()], cx);
    }

    /// Delete the triggers of one row of bot `id`.
    pub fn delete_triggers(&mut self, id: &str, triggers: &[String], cx: &mut Context<Self>) {
        let writes = triggers.iter().cloned().map(TriggerWrite::Delete).collect();
        self.write_triggers(id, writes, cx);
    }

    /// Send `writes` on bot `id`'s triggers as one write, one call each: the list takes each answer that came, and
    /// the first failure says why.
    pub fn write_triggers(&mut self, id: &str, writes: Vec<TriggerWrite>, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway.clone() else {
            return;
        };
        if writes.is_empty() {
            return;
        }
        let calls: Vec<_> = writes
            .into_iter()
            .map(|write| {
                let (verb, path, body, gone) = match write {
                    TriggerWrite::Put(trigger, request) => (
                        Verb::Put,
                        bot_triggers::trigger(id, &trigger),
                        serde_json::to_value(&request).ok(),
                        None,
                    ),
                    TriggerWrite::Post(request) => (
                        Verb::Post,
                        bot_triggers::triggers(id),
                        serde_json::to_value(&request).ok(),
                        None,
                    ),
                    TriggerWrite::Delete(trigger) => {
                        (Verb::Delete, bot_triggers::trigger(id, &trigger), None, Some(trigger))
                    }
                };
                let call = gateway.write_keyed(verb, path, body, uuid::Uuid::new_v4().to_string());
                (call, gone)
            })
            .collect();
        let key = id.to_string();
        self.trigger_writes.insert(key.clone(), WriteState::Sending);
        let org = self.org.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut done = Vec::new();
            let mut failed = None;
            for (call, gone) in calls {
                match (call.await, gone) {
                    (Ok(_), Some(gone)) => done.push(Done::Gone(gone)),
                    (Ok(value), None) => match bot_triggers::read_trigger(&value) {
                        Some(saved) => done.push(Done::Saved(Box::new(saved))),
                        None => {
                            failed.get_or_insert_with(|| "Nexus answered with no trigger. Try again.".to_string());
                        }
                    },
                    (Err(error), _) => {
                        failed.get_or_insert_with(|| error.to_string());
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if this.org != org {
                    return;
                }
                for done in done {
                    match done {
                        Done::Saved(saved) => this.put_trigger(&key, *saved),
                        Done::Gone(gone) => {
                            if let Some(Load::Ready(list)) = this.triggers.get_mut(&key) {
                                list.retain(|trigger| trigger.id != gone);
                            }
                        }
                    }
                }
                let state = failed.map_or(WriteState::Idle, WriteState::Failed);
                this.trigger_writes.insert(key.clone(), state);
                cx.emit(BotsEvent::Triggers(key));
                cx.notify();
            });
        });
        self.calls.insert(Call::TriggerWrite(id.to_string()), task);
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
