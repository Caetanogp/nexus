//! Track lead drafts until Codex completes them or takes a steer.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{Driver, Turn};
use crate::driver::Out;
use crate::event::WbEvent;

#[derive(Default)]
pub(super) struct LeadReplies {
    streaming: HashMap<String, String>,
    withdrawn: HashSet<String>,
    last_turn: Option<String>,
    steered: bool,
}

impl LeadReplies {
    pub(super) fn started(&mut self) {
        self.withdrawn.clear();
    }

    pub(super) fn ended(&mut self, id: String) {
        self.last_turn = Some(id);
        self.clear_streaming();
    }

    pub(super) fn clear_streaming(&mut self) {
        self.streaming.clear();
        self.steered = false;
    }

    pub(super) fn withdraw_at_steer(&mut self, out: &mut Vec<Out>) {
        self.steered = true;
        let mut ids: Vec<_> = self.streaming.drain().map(|(id, _)| id).collect();
        ids.sort_unstable();
        for id in ids {
            self.withdrawn.insert(id.clone());
            out.push(Out::WithdrawDraft { id, parent: None });
        }
    }
}

enum ReplyScope {
    Current,
    BeforeName,
    Legacy,
    Stale,
}

impl Driver {
    fn lead_reply_scope(&self, params: &Value) -> ReplyScope {
        let Some(turn) = params.get("turnId").and_then(Value::as_str) else {
            return ReplyScope::Legacy;
        };
        let own_thread = params
            .get("threadId")
            .and_then(Value::as_str)
            .is_some_and(|thread| Some(thread) == self.thread.as_deref());
        match &self.turn {
            Turn::Running { id } if id != turn => ReplyScope::Stale,
            Turn::Running { .. } if own_thread => ReplyScope::Current,
            Turn::Idle | Turn::Starting { .. } if self.lead_replies.last_turn.as_deref() == Some(turn) => {
                ReplyScope::Stale
            }
            Turn::Idle | Turn::Starting { .. } if own_thread => ReplyScope::BeforeName,
            Turn::Idle | Turn::Starting { .. } | Turn::Running { .. } => ReplyScope::Legacy,
        }
    }

    pub(super) fn lead_reply_delta(&mut self, params: &Value) -> Vec<Out> {
        let Some(id) = params.get("itemId").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            return vec![];
        };
        let scope = self.lead_reply_scope(params);
        let replies = &mut self.lead_replies;
        match scope {
            ReplyScope::Stale => return vec![],
            ReplyScope::Current | ReplyScope::Legacy if replies.withdrawn.contains(id) => return vec![],
            // A replay without a turn ID cannot open a new draft after a steer.
            ReplyScope::Legacy
                if replies.steered
                    && params.get("turnId").and_then(Value::as_str).is_none()
                    && !replies.streaming.contains_key(id) =>
            {
                return vec![];
            }
            ReplyScope::Current | ReplyScope::Legacy | ReplyScope::BeforeName => {}
        }
        let draft = replies.streaming.entry(id.into()).or_default();
        draft.push_str(params.get("delta").and_then(Value::as_str).unwrap_or_default());
        vec![Out::Delta {
            id: id.into(),
            text: draft.clone(),
            parent: None,
        }]
    }

    pub(super) fn complete_lead_reply(&mut self, params: &Value) -> Vec<Out> {
        let Some(id) = params
            .pointer("/item/id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            return vec![];
        };
        let Some(reply) = params.pointer("/item/text").and_then(Value::as_str) else {
            return vec![];
        };
        let scope = self.lead_reply_scope(params);
        if matches!(scope, ReplyScope::Stale) {
            return vec![];
        }
        if !reply.trim().is_empty() {
            self.lead_replies.streaming.remove(id);
            return vec![Out::Event(WbEvent::Text {
                id: id.into(),
                text: reply.into(),
                parent: None,
            })];
        }
        match scope {
            ReplyScope::Current => {
                self.lead_replies.withdrawn.insert(id.into());
                self.lead_replies
                    .streaming
                    .remove(id)
                    .map(|_| Out::WithdrawDraft {
                        id: id.into(),
                        parent: None,
                    })
                    .into_iter()
                    .collect()
            }
            ReplyScope::BeforeName | ReplyScope::Legacy | ReplyScope::Stale => vec![],
        }
    }
}
