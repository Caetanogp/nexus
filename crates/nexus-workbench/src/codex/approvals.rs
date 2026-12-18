//! Pending Codex approvals and the child commands they can hold open.

use serde_json::{Map, Value, json};

use super::{Driver, Steer, Turn, input, text};
use crate::codex_computer_use;
use crate::driver::{Background, Out};

pub(super) struct ApprovalRequest {
    id: Value,
    owner: Owner,
    kind: ApprovalKind,
}

enum Owner {
    Lead,
    Child(String),
}

pub(super) enum ApprovalKind {
    Command(String),
    Edit,
    Question,
    Elicitation(Value),
}

impl ApprovalRequest {
    pub(super) fn child_command(&self) -> Option<(&str, &str)> {
        match &self.kind {
            ApprovalKind::Command(item) => match &self.owner {
                Owner::Child(thread) => Some((thread, item)),
                Owner::Lead => None,
            },
            ApprovalKind::Edit | ApprovalKind::Question | ApprovalKind::Elicitation(_) => None,
        }
    }
}

impl Driver {
    pub(super) fn register_approval(
        &mut self,
        id: Value,
        params: &Value,
        item: &str,
        kind: ApprovalKind,
    ) -> (String, Option<String>) {
        // Codex numbers requests from zero in each run. The item keeps card IDs apart across runs.
        let request_id = format!(
            "{item}#{}",
            id.as_u64().map_or_else(|| text(Some(&id)), |n| n.to_string())
        );
        let child = params
            .get("threadId")
            .and_then(Value::as_str)
            .and_then(|thread| self.children.get(thread).map(|child| (thread, child)));
        let (owner, parent) = match child {
            Some((thread, child)) => (Owner::Child(thread.into()), Some(child.call.clone())),
            None => (Owner::Lead, None),
        };
        self.approvals
            .insert(request_id.clone(), ApprovalRequest { id, owner, kind });
        (request_id, parent)
    }

    /// Codex's request ID is unique across threads on this connection.
    pub(super) fn resolved(&mut self, params: &Value) -> Vec<Out> {
        let Some(id) = params.get("requestId") else {
            return vec![];
        };
        let Some(request_id) = self
            .approvals
            .iter()
            .find_map(|(ours, request)| (&request.id == id).then(|| ours.clone()))
        else {
            return vec![];
        };
        let request = self.approvals.remove(&request_id);
        let mut out = vec![Out::Cancelled { request_id }];
        if let Some((thread, item)) = request.as_ref().and_then(ApprovalRequest::child_command)
            && let Some(child) = self.children.get_mut(thread)
            && child.finish_command(item)
        {
            out.push(Out::Background(Background::Ended(thread.into())));
        }
        out
    }

    pub(super) fn allow_approval(
        &mut self,
        request_id: &str,
        answers: Option<Map<String, Value>>,
        remember: Option<Value>,
    ) -> Vec<Out> {
        let Some(request) = self.approvals.remove(request_id) else {
            return vec![];
        };
        let result = match request.kind {
            ApprovalKind::Command(_) | ApprovalKind::Edit => {
                json!({"decision": remember.unwrap_or_else(|| json!("accept"))})
            }
            ApprovalKind::Question => question_result(answers.unwrap_or_default()),
            ApprovalKind::Elicitation(params) => {
                let scope = codex_computer_use::Accept::from_raw(remember.as_ref());
                codex_computer_use::accept(&params, scope).unwrap_or_else(|| codex_computer_use::refuse(true))
            }
        };
        vec![reply(request.id, result)]
    }

    pub(super) fn deny_approval(&mut self, request_id: &str, message: Option<String>) -> Vec<Out> {
        let Some(request) = self.approvals.remove(request_id) else {
            return vec![];
        };
        let result = match request.kind {
            ApprovalKind::Command(_) | ApprovalKind::Edit => json!({"decision": "decline"}),
            ApprovalKind::Question => return vec![reply(request.id, question_result(Map::new()))],
            ApprovalKind::Elicitation(_) => return vec![reply(request.id, codex_computer_use::refuse(false))],
        };
        let mut out = vec![reply(request.id, result)];
        // A child's decline goes without a reason. The log keeps it, and the lead has its own turn.
        if let (Owner::Lead, Some(reason), Turn::Running { id }) =
            (request.owner, message.filter(|m| !m.trim().is_empty()), &self.turn)
        {
            let id = id.clone();
            out.extend(self.steer(&id, Steer::DenialReason(input(&reason, &[]))));
        }
        out
    }
}

fn reply(id: Value, result: Value) -> Out {
    Out::Reply(json!({"id": id, "result": result}).to_string())
}

fn question_result(answers: Map<String, Value>) -> Value {
    let answers: Map<String, Value> = answers
        .into_iter()
        .map(|(key, value)| {
            let values = match value {
                Value::Array(values) => values.into_iter().filter(Value::is_string).collect(),
                Value::String(value) => vec![Value::String(value)],
                _ => vec![],
            };
            (key, json!({"answers": values}))
        })
        .collect();
    json!({"answers": answers})
}
