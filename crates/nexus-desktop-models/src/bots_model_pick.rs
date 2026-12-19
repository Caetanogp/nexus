//! A bot's model, reasoning and speed, picked from its chat's model chip. They are the bot's own settings: a pick
//! changes every run from the next one, its schedules too. The run at work keeps its model.
//!
//! The chip shows a pick at once. If Gateway refuses it, the bot goes back to what it was and [`Bots::picking`] says
//! why, for the composer's note line. A pick made while a run works leaves a mark in the chat after that run
//! ([`Bots::model_marks`]): the runs below it use the new settings.

use nexus_client::bot_work::UpdateBotRequest;
use nexus_client::bots::{self, Bot, BotEffort};
use nexus_desktop_services::gateway_call::Verb;

use super::{Bots, BotsEvent, Call, Chat, Load, WriteState};
use crate::bots_rows::refusal_line;

/// One change of a bot's model settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelChange {
    /// Run `model` (the agent's default when None). `agent` changes the coding agent too, where Gateway takes it.
    Model {
        agent: Option<String>,
        model: Option<String>,
    },
    /// Reason at this level; the agent's default when None.
    Effort(Option<BotEffort>),
    /// The model's fast mode on or off.
    Fast(bool),
    /// The first change, then the second, in one PATCH: one answer keeps or undoes both. A Reasoning or Speed pick on
    /// a model the bot doesn't run moves it there too.
    Both(Box<ModelChange>, Box<ModelChange>),
}

/// Where the next runs change: after run `after`, they use these settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelMark {
    pub after: String,
    pub model: Option<String>,
    pub effort: Option<BotEffort>,
    pub fast: bool,
}

/// `bot` with `change` made, as the chip shows it before Gateway answers.
pub fn apply(bot: &Bot, change: &ModelChange) -> Bot {
    let mut bot = bot.clone();
    match change {
        ModelChange::Model { agent, model } => {
            if let Some(agent) = agent {
                bot.agent = agent.clone();
            }
            bot.model = model.clone();
        }
        ModelChange::Effort(effort) => bot.effort = *effort,
        ModelChange::Fast(fast) => bot.fast = Some(*fast),
        ModelChange::Both(first, then) => return apply(&apply(&bot, first), then),
    }
    bot
}

/// The PATCH that makes `change`: only its own fields.
pub fn request(change: &ModelChange) -> UpdateBotRequest {
    match change {
        ModelChange::Model { agent, model } => UpdateBotRequest {
            agent: agent.clone(),
            model: Some(model.clone()),
            ..Default::default()
        },
        ModelChange::Effort(effort) => UpdateBotRequest {
            effort: Some(*effort),
            ..Default::default()
        },
        ModelChange::Fast(fast) => UpdateBotRequest {
            fast: Some(*fast),
            ..Default::default()
        },
        ModelChange::Both(first, then) => {
            let (first, then) = (request(first), request(then));
            UpdateBotRequest {
                agent: then.agent.or(first.agent),
                model: then.model.or(first.model),
                effort: then.effort.or(first.effort),
                fast: then.fast.or(first.fast),
                ..Default::default()
            }
        }
    }
}

/// The run a pick made now marks: the newest one, while it is queued or at work. None at rest.
pub fn marked_run(chat: Option<&Chat>) -> Option<String> {
    let chat = chat?;
    let newest = chat.cards.iter().find(|card| super::chat::live(card.run.status))?;
    Some(newest.run.id.clone())
}

impl Bots {
    /// Make `change` to bot `id`. The chip shows it at once; a refusal puts the bot back and says why
    /// ([`Bots::picking`]). Ends with [`BotsEvent::Updated`].
    pub fn pick_model(&mut self, id: &str, change: ModelChange, cx: &mut gpui_kit::Context<Self>) {
        let (Some(gateway), Some(before)) = (self.gateway.clone(), self.bot(id).cloned()) else {
            return;
        };
        let after = apply(&before, &change);
        let mark = marked_run(self.chats.get(id).and_then(Load::ready)).map(|run| ModelMark {
            after: run,
            model: after.model.clone(),
            effort: after.effort,
            fast: after.fast.unwrap_or(false),
        });
        // The refusal line names the agent and model this pick asked for.
        let (agent, model) = (after.agent.clone(), after.model.clone());
        self.put(after);
        let marks = self.model_marks.entry(id.to_string()).or_default();
        let marked = mark.clone();
        if let Some(mark) = mark {
            // One mark per run: a second pick during the same run says the newest settings.
            marks.retain(|old| old.after != mark.after);
            marks.push(mark);
        }
        let body = serde_json::to_value(request(&change)).ok();
        let call = gateway.write_keyed(Verb::Patch, bots::one(id), body, uuid::Uuid::new_v4().to_string());
        let key = id.to_string();
        self.picking.insert(key.clone(), WriteState::Sending);
        self.call_detailed(Call::Pick(key.clone()), call, cx, move |this, answer, cx| {
            let state = match answer.map(|value| bots::read_bot(&value)) {
                Ok(Some(bot)) => {
                    this.put(bot);
                    WriteState::Idle
                }
                Ok(None) => this.undo_pick(&key, before, marked, "Nexus answered with no bot. Try again.".into()),
                Err(error) => {
                    let line = refusal_line(&error, &agent, model.as_deref());
                    this.undo_pick(&key, before, marked, line)
                }
            };
            this.picking.insert(key.clone(), state);
            cx.emit(BotsEvent::Updated(key));
        });
        cx.notify();
    }

    /// Put bot `id` back as it was before a refused pick, without the mark the pick left.
    fn undo_pick(&mut self, id: &str, before: Bot, mark: Option<ModelMark>, line: String) -> WriteState {
        self.put(before);
        if let (Some(mark), Some(marks)) = (mark, self.model_marks.get_mut(id)) {
            marks.retain(|old| *old != mark);
        }
        WriteState::Failed(line)
    }

    /// Bot `id`'s last model pick: on its way, refused with the line to show, or done.
    pub fn picking(&self, id: &str) -> &WriteState {
        self.picking.get(id).unwrap_or(&WriteState::Idle)
    }

    /// The person read the refusal: the note goes.
    pub fn clear_picking(&mut self, id: &str, cx: &mut gpui_kit::Context<Self>) {
        if matches!(self.picking.get(id), Some(WriteState::Failed(_))) {
            self.picking.remove(id);
            cx.notify();
        }
    }

    /// Where bot `id`'s chat marks a change of model settings, oldest first.
    pub fn model_marks(&self, id: &str) -> &[ModelMark] {
        self.model_marks.get(id).map_or(&[], Vec::as_slice)
    }
}
