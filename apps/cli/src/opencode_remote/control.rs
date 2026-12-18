//! A phone's commands for an OpenCode run, through the run's server. A message is a prompt (OpenCode steers the turn
//! with it while one runs), Stop interrupts the turn, and an approval answers OpenCode's permission request or form.
//! The TUI sees the same requests, and the first answer wins: the server's event stream says how each one was answered,
//! by whom it was, and the session log records that.
//!
//! What it reads becomes the session log's events ([`WbEvent::Approval`], [`WbEvent::ApprovalResolved`] and the
//! phone's notices), on `events`. The conversation's reader (`session_log/opencode.rs`) logs everything else.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use nexus_workbench::event::{Decision, PermissionSuggestion, WbEvent};
use nexus_workbench::session_sync::control::{Action, notices};
use nexus_workbench::session_sync::control_loop::Performer;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, watch};

use super::Api;
use super::api::is_id;
use super::form::{self, QUESTION_TOOL};
use crate::session_log::Performed;

/// How long the control waits before it opens the event stream again.
const AGAIN: Duration = Duration::from_secs(2);

/// One of OpenCode's open requests.
enum Asked {
    Permission {
        tool: String,
        /// Whether OpenCode can keep the answer (`always`).
        keeps: bool,
        answered: Option<Decision>,
    },
    Form {
        fields: Vec<Value>,
    },
}

#[derive(Default)]
struct State {
    session: Option<String>,
    asked: HashMap<String, Asked>,
}

pub struct Control {
    api: Api,
    state: Mutex<State>,
    events: mpsc::UnboundedSender<WbEvent>,
}

impl Control {
    pub fn new(api: Api, events: mpsc::UnboundedSender<WbEvent>) -> Arc<Control> {
        Arc::new(Control {
            api,
            state: Mutex::default(),
            events,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn emit(&self, event: WbEvent) {
        let _ = self.events.send(event);
    }

    /// Follows the session once the log knows it: its open requests, then the server's events, until `stop`.
    pub async fn run(
        self: Arc<Self>,
        mut conversation: watch::Receiver<Option<String>>,
        mut stop: watch::Receiver<bool>,
    ) {
        let session = tokio::select! {
            found = conversation.wait_for(Option::is_some) => match found {
                Ok(id) => id.clone().unwrap_or_default(),
                Err(_) => return,
            },
            _ = stop.wait_for(|stopped| *stopped) => return,
        };
        if !is_id(&session, "ses") {
            return;
        }
        self.lock().session = Some(session);
        loop {
            tokio::select! {
                _ = self.follow() => {}
                _ = stop.wait_for(|stopped| *stopped) => return,
            }
            tokio::select! {
                _ = tokio::time::sleep(AGAIN) => {}
                _ = stop.wait_for(|stopped| *stopped) => return,
            }
        }
    }

    /// Reads the event stream until it ends. The open requests are read after it opens, so none falls between.
    async fn follow(&self) -> Result<(), String> {
        let mut stream = self.api.events().await?;
        self.open_requests().await;
        let mut buffer: Vec<u8> = Vec::new();
        while let Some(chunk) = stream
            .chunk()
            .await
            .map_err(|_| "OpenCode's event stream ended".to_string())?
        {
            buffer.extend(chunk.iter().filter(|byte| **byte != b'\r'));
            while let Some(end) = buffer.windows(2).position(|pair| pair == b"\n\n") {
                let frame: Vec<u8> = buffer.drain(..end + 2).collect();
                if let Some(event) = frame_event(&frame) {
                    self.event(&event);
                }
            }
        }
        Ok(())
    }

    async fn open_requests(&self) {
        let Some(session) = self.lock().session.clone() else {
            return;
        };
        if let Ok(open) = self.api.get(&format!("/api/session/{session}/permission")).await {
            for request in open.get("data").and_then(Value::as_array).into_iter().flatten() {
                self.permission_asked(request);
            }
        }
        if let Ok(open) = self.api.get(&format!("/api/session/{session}/form")).await {
            for asked in open.get("data").and_then(Value::as_array).into_iter().flatten() {
                self.form_created(asked);
            }
        }
    }

    /// One of the server's events, for this session.
    fn event(&self, event: &Value) {
        let data = event.get("data").unwrap_or(&Value::Null);
        let id = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        match event.get("type").and_then(Value::as_str).unwrap_or_default() {
            "permission.asked" => self.permission_asked(data),
            "permission.replied" if self.ours(data) => {
                let decision = match data.get("reply").and_then(Value::as_str) {
                    Some("once") => Decision::Allow,
                    Some("always") => Decision::AllowSession,
                    _ => Decision::Deny,
                };
                self.resolved(&id("requestID"), decision);
            }
            "form.created" => self.form_created(data.get("form").unwrap_or(&Value::Null)),
            "form.replied" if self.ours(data) => self.resolved(&id("id"), Decision::Allow),
            "form.cancelled" if self.ours(data) => self.resolved(&id("id"), Decision::Deny),
            _ => {}
        }
    }

    fn ours(&self, data: &Value) -> bool {
        let state = self.lock();
        state.session.is_some() && data.get("sessionID").and_then(Value::as_str) == state.session.as_deref()
    }

    /// A permission request (`Permission.Request`) becomes the log's approval.
    fn permission_asked(&self, request: &Value) {
        let Some(id) = request.get("id").and_then(Value::as_str).filter(|id| is_id(id, "per")) else {
            return;
        };
        if !self.ours(request) || self.lock().asked.contains_key(id) {
            return;
        }
        let action = request.get("action").and_then(Value::as_str).unwrap_or("tool");
        let resources: Vec<&str> = request
            .get("resources")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let (tool, input) = match action {
            "shell" | "bash" => ("Bash".to_string(), json!({"command": resources.join(" ")})),
            "edit" | "write" => ("Edit".to_string(), json!({"file_path": resources.first()})),
            other => (other.to_string(), json!({"resources": resources})),
        };
        let keeps = request
            .get("save")
            .and_then(Value::as_array)
            .is_some_and(|save| !save.is_empty());
        let suggestions = if keeps {
            vec![PermissionSuggestion {
                kind: "always".into(),
                label: "Always allow; OpenCode keeps the rule for this project".into(),
                raw: json!("always"),
            }]
        } else {
            vec![]
        };
        self.lock().asked.insert(
            id.to_string(),
            Asked::Permission {
                tool: tool.clone(),
                keeps,
                answered: None,
            },
        );
        self.emit(WbEvent::Approval {
            request_id: id.to_string(),
            tool_use_id: request.pointer("/source/id").and_then(Value::as_str).map(String::from),
            tool,
            input,
            description: request
                .get("message")
                .and_then(Value::as_str)
                .filter(|message| !message.is_empty())
                .map(String::from),
            suggestions,
            parent: None,
        });
    }

    /// A form (`Form.Info`) becomes the log's question.
    fn form_created(&self, asked: &Value) {
        let Some(id) = asked.get("id").and_then(Value::as_str).filter(|id| is_id(id, "frm")) else {
            return;
        };
        if !self.ours(asked) || self.lock().asked.contains_key(id) {
            return;
        }
        let fields = asked
            .get("fields")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let title = asked.get("title").and_then(Value::as_str).unwrap_or_default();
        let input = form::questions(title, &fields);
        self.lock().asked.insert(id.to_string(), Asked::Form { fields });
        self.emit(WbEvent::Approval {
            request_id: id.to_string(),
            tool_use_id: None,
            tool: QUESTION_TOOL.into(),
            input,
            description: Some(title.to_string()).filter(|title| !title.is_empty()),
            suggestions: vec![],
            parent: None,
        });
    }

    /// A request ended: the phone's answer when it gave one, else the answer OpenCode reports.
    fn resolved(&self, id: &str, reported: Decision) {
        let decision = match self.lock().asked.remove(id) {
            None => return,
            Some(Asked::Permission {
                answered: Some(decision),
                ..
            }) => decision,
            Some(_) => reported,
        };
        self.emit(WbEvent::ApprovalResolved {
            request_id: id.to_string(),
            decision,
            message: None,
        });
    }

    async fn perform_action(&self, action: Action) -> Result<(), String> {
        let session = self
            .lock()
            .session
            .clone()
            .ok_or("OpenCode's session is not known yet")?;
        match action {
            Action::Send { text } => {
                self.emit(WbEvent::notice(notices::SENT));
                self.api
                    .post(&format!("/api/session/{session}/prompt"), json!({"text": text}))
                    .await?;
                Ok(())
            }
            // OpenCode keeps the conversation. Nothing to stop is no error.
            Action::Stop => {
                self.emit(WbEvent::notice(notices::STOPPED));
                self.api
                    .post(&format!("/api/session/{session}/interrupt"), json!({}))
                    .await?;
                Ok(())
            }
            // OpenCode switches the model for the session's next provider turn.
            Action::Model { model } => {
                let reference = model_ref(&model)?;
                self.api
                    .post(&format!("/api/session/{session}/model"), json!({"model": reference}))
                    .await?;
                self.emit(WbEvent::notice(notices::model_notice(&model)));
                Ok(())
            }
            Action::Approve {
                request_id,
                decision,
                message,
                answers,
            } => self.approve(&session, &request_id, decision, message, answers).await,
        }
    }

    async fn approve(
        &self,
        session: &str,
        request_id: &str,
        decision: Decision,
        message: Option<String>,
        answers: Option<Map<String, Value>>,
    ) -> Result<(), String> {
        const GONE: &str = "That request was already answered, or OpenCode withdrew it.";
        if decision == Decision::Expired {
            return Err("An expired answer is never sent.".into());
        }
        enum Answer {
            Permission(String, Decision, &'static str),
            Form(Vec<Value>),
        }
        let answer = match self.lock().asked.get_mut(request_id) {
            Some(Asked::Permission { tool, keeps, answered }) if answered.is_none() => {
                // With no rule to keep, the call is allowed once, and the session says so.
                let (decision, reply) = match decision {
                    Decision::AllowSession if *keeps => (Decision::AllowSession, "always"),
                    Decision::Deny => (Decision::Deny, "reject"),
                    _ => (Decision::Allow, "once"),
                };
                *answered = Some(decision);
                Answer::Permission(tool.clone(), decision, reply)
            }
            Some(Asked::Form { fields }) => Answer::Form(fields.clone()),
            _ => return Err(GONE.into()),
        };
        match answer {
            Answer::Permission(tool, decision, reply) => {
                let path = format!("/api/session/{session}/permission/{request_id}/reply");
                let sent = self
                    .api
                    .post(&path, json!({"decision": reply, "message": message}))
                    .await;
                if let Err(why) = sent {
                    if let Some(Asked::Permission { answered, .. }) = self.lock().asked.get_mut(request_id) {
                        *answered = None;
                    }
                    return Err(why);
                }
                self.emit(WbEvent::notice(notices::approval_notice(
                    &tool,
                    decision,
                    decision == Decision::AllowSession,
                )));
            }
            Answer::Form(_) if decision == Decision::Deny => {
                self.api
                    .delete(&format!("/api/session/{session}/form/{request_id}"))
                    .await?;
                self.emit(WbEvent::notice(notices::approval_notice(
                    QUESTION_TOOL,
                    Decision::Deny,
                    false,
                )));
            }
            Answer::Form(fields) => {
                let answers = answers
                    .filter(|answers| !answers.is_empty())
                    .ok_or("Answer the question before you allow it.")?;
                let answer = form::answer(&fields, &answers)?;
                self.api
                    .post(
                        &format!("/api/session/{session}/form/{request_id}/reply"),
                        json!({"answer": answer}),
                    )
                    .await?;
                self.emit(WbEvent::notice(notices::approval_notice(
                    QUESTION_TOOL,
                    Decision::Allow,
                    false,
                )));
            }
        }
        Ok(())
    }
}

impl Performer for Control {
    fn ready(&self) -> bool {
        self.lock().session.is_some()
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, action: Action) -> Performed<'a> {
        Box::pin(self.perform_action(action))
    }
}

/// A server-sent event's JSON: its `data:` lines joined. None for a comment (`: heartbeat`) or a frame that is not
/// JSON.
fn frame_event(frame: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(frame).ok()?;
    let data: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .collect();
    if data.is_empty() {
        return None;
    }
    serde_json::from_str(&data.join("\n")).ok()
}

/// OpenCode's reference for a model the phone names as its offers list does: `provider/model`. The model's own id may
/// hold more slashes; the provider's does not.
fn model_ref(model: &str) -> Result<Value, String> {
    match model.split_once('/') {
        Some((provider, id)) if !provider.is_empty() && !id.is_empty() => Ok(json!({"providerID": provider, "id": id})),
        _ => Err("OpenCode names a model as provider/model.".into()),
    }
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
