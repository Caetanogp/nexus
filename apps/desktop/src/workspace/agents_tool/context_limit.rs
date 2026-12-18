//! Last reported autocompact limits, folded from Nexus's own session events.
//! A prompt alone never confirms a setting. Vendor settings files are not read.

use nexus_workbench::event::{SessionAgent, StoredEvent, TurnStatus, WbEvent};
use std::collections::HashMap;

#[derive(Clone, Default)]
pub(super) struct Reports {
    model: Option<String>,
    limits: HashMap<String, u64>,
    pending: Option<Pending>,
}

#[derive(Clone)]
struct Pending {
    seq: i64,
    model: Option<String>,
    requested: Option<u64>,
    reported: Option<u64>,
}

impl Reports {
    pub(super) fn push(&mut self, events: &[StoredEvent]) {
        for stored in events {
            match &stored.event {
                WbEvent::Session { model, .. } => {
                    self.model = model.as_deref().map(model_key);
                    self.pending = None;
                }
                WbEvent::Connection { connection } => {
                    self.model = connection.model.as_deref().map(model_key);
                }
                WbEvent::AgentSwitched { .. } => *self = Self::default(),
                WbEvent::User { text, from, .. } => {
                    self.pending = from
                        .is_none()
                        .then(|| command(text))
                        .flatten()
                        .map(|requested| Pending {
                            seq: stored.seq,
                            model: self.model.clone(),
                            requested,
                            reported: None,
                        });
                }
                WbEvent::Text { text, parent: None, .. } | WbEvent::Notice { text, .. } => {
                    if let Some(pending) = &mut self.pending
                        && let Some(tokens) = confirmation(text)
                    {
                        pending.reported = (Some(tokens) == pending.requested).then_some(tokens);
                    }
                }
                WbEvent::TurnEnd { status, error, .. } => {
                    if let Some(pending) = self.pending.take()
                        && *status == TurnStatus::Completed
                        && error.is_none()
                    {
                        match (pending.model, pending.reported) {
                            (Some(model), Some(tokens)) => {
                                self.limits.insert(model, tokens);
                            }
                            // Auto/off can affect all models. An unknown response cannot preserve stale reports.
                            _ => {
                                self.limits.clear();
                            }
                        }
                    }
                }
                WbEvent::QueueCancel { seq } if self.pending.as_ref().is_some_and(|pending| pending.seq == *seq) => {
                    self.pending = None;
                }
                _ => {}
            }
        }
    }

    pub(super) fn limit(&self, agent: SessionAgent, model: Option<&str>) -> Option<u64> {
        if agent != SessionAgent::Claude {
            return None;
        }
        let model = model.map(model_key).or_else(|| self.model.clone())?;
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.model.as_ref().is_none_or(|key| *key == model))
        {
            return None;
        }
        self.limits.get(&model).copied()
    }
}

fn model_key(model: &str) -> String {
    let native = SessionAgent::Claude.native_model(model);
    native.rsplit('/').next().unwrap_or(&native).to_ascii_lowercase()
}

fn command(text: &str) -> Option<Option<u64>> {
    let mut words = text.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("/autocompact") {
        return None;
    }
    let value = words.next().and_then(tokens);
    Some(if words.next().is_none() { value } else { None })
}

fn confirmation(text: &str) -> Option<u64> {
    let (model, value) = text
        .trim()
        .strip_prefix("Auto-compact window for ")?
        .split_once(" set to ")?;
    if model.is_empty() {
        return None;
    }
    tokens(value.strip_suffix(" tokens")?)
}

fn tokens(value: &str) -> Option<u64> {
    let (number, factor) = match value.as_bytes().last()? {
        b'k' | b'K' => (&value[..value.len() - 1], 1_000),
        b'm' | b'M' => (&value[..value.len() - 1], 1_000_000),
        _ => (value, 1),
    };
    number
        .parse::<u64>()
        .ok()?
        .checked_mul(factor)
        .filter(|tokens| *tokens > 0)
}

#[cfg(test)]
#[path = "context_limit_tests.rs"]
mod tests;
