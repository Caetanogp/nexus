//! A phone's commands for a Grok run, through the CLI's ACP client of the run's leader. The client loads the TUI's
//! session (`session/load`) and then sees what the TUI sees. A message is a prompt (`session/prompt`; Grok queues it
//! while a turn runs), Stop cancels the turn (the `session/cancel` notification), and an approval answers Grok's
//! `session/request_permission`. Grok asks every client. The first answer wins, and Grok tells the others with
//! `interaction_resolved`. The client never answers a request the phone did not answer: the TUI does.
//!
//! What it reads becomes the session log's events ([`WbEvent::Approval`], [`WbEvent::ApprovalResolved`] and the
//! phone's notices), on `events`. The transcript reader (`session_log/grok.rs`) logs everything else.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use nexus_workbench::event::{Decision, WbEvent};
use nexus_workbench::session_sync::control::{Action, notices};
use nexus_workbench::session_sync::control_loop::Performer;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::{mpsc, oneshot, watch};

use crate::session_log::Performed;

/// How long the control waits before it joins the leader again.
const AGAIN: Duration = Duration::from_secs(2);
/// How long a prompt waits for Grok to refuse it. Grok answers a prompt it took only when its turn ends.
const REFUSAL: Duration = Duration::from_secs(1);
const GONE: &str = "That request was already answered, or Grok withdrew it.";

/// A connection to the leader: Grok's ACP client process, or a test's fake.
pub struct Pipe {
    pub read: Box<dyn AsyncBufRead + Send + Unpin>,
    pub write: Box<dyn AsyncWrite + Send + Unpin>,
    /// The client process, stopped when the pipe goes.
    pub child: Option<tokio::process::Child>,
}

/// One of Grok's open permission requests, by its tool call.
struct Asked {
    /// The JSON-RPC id of Grok's request on this connection.
    rpc: Value,
    tool: String,
    options: Vec<Value>,
    answered: Option<Decision>,
    /// Answered in the TUI: the tool call's next status says how.
    elsewhere: bool,
}

#[derive(Default)]
struct State {
    session: Option<String>,
    /// The connection's outgoing lines, once the session is loaded.
    out: Option<mpsc::UnboundedSender<Value>>,
    replies: HashMap<u64, oneshot::Sender<Value>>,
    asked: HashMap<String, Asked>,
}

pub struct Control {
    cwd: std::path::PathBuf,
    state: Mutex<State>,
    next: AtomicU64,
    events: mpsc::UnboundedSender<WbEvent>,
}

impl Control {
    pub fn new(cwd: &std::path::Path, events: mpsc::UnboundedSender<WbEvent>) -> Arc<Control> {
        Arc::new(Control {
            cwd: cwd.to_path_buf(),
            state: Mutex::default(),
            next: AtomicU64::new(1),
            events,
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn emit(&self, event: WbEvent) {
        let _ = self.events.send(event);
    }

    /// Joins the session once the log knows it, and again whenever the connection ends, until `stop`.
    pub async fn run(
        self: Arc<Self>,
        connect: impl Fn() -> std::io::Result<Pipe>,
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
        self.lock().session = Some(session);
        loop {
            if let Ok(pipe) = connect() {
                tokio::select! {
                    _ = self.follow(pipe) => {}
                    _ = stop.wait_for(|stopped| *stopped) => return,
                }
                self.disconnected();
            }
            tokio::select! {
                _ = tokio::time::sleep(AGAIN) => {}
                _ = stop.wait_for(|stopped| *stopped) => return,
            }
        }
    }

    /// Loads the session on a new connection, then reads it until it ends.
    async fn follow(&self, pipe: Pipe) {
        let Pipe { read, write, child } = pipe;
        let (out, lines) = mpsc::unbounded_channel();
        let writing = tokio::spawn(write_lines(write, lines));
        let reading = self.read(read);
        tokio::pin!(reading);
        let loaded = async {
            let session = self.lock().session.clone().unwrap_or_default();
            let init = json!({"protocolVersion": 1, "clientCapabilities": {}});
            ok(self.call(&out, "initialize", init).await?)?;
            let load = json!({"sessionId": session, "cwd": self.cwd, "mcpServers": []});
            ok(self.call(&out, "session/load", load).await?)
        };
        let loaded = tokio::select! {
            _ = &mut reading => false,
            loaded = loaded => loaded.is_ok(),
        };
        if loaded {
            self.lock().out = Some(out.clone());
            reading.await;
        }
        drop(out);
        writing.abort();
        drop(child);
    }

    /// Sends a request and waits for its answer.
    async fn call(&self, out: &mpsc::UnboundedSender<Value>, method: &str, params: Value) -> Result<Value, String> {
        let answer = self.request(out, method, params)?;
        answer.await.map_err(|_| "Grok's client stopped".to_string())
    }

    fn request(
        &self,
        out: &mpsc::UnboundedSender<Value>,
        method: &str,
        params: Value,
    ) -> Result<oneshot::Receiver<Value>, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        self.lock().replies.insert(id, answer);
        out.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .map_err(|_| "Grok's client stopped".to_string())?;
        Ok(answered)
    }

    async fn read(&self, mut read: Box<dyn AsyncBufRead + Send + Unpin>) {
        let mut line = String::new();
        loop {
            line.clear();
            match read.read_line(&mut line).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            if let Ok(message) = serde_json::from_str::<Value>(&line) {
                self.message(message);
            }
        }
    }

    /// The connection ended: its requests can no longer be answered here.
    fn disconnected(&self) {
        let asked: Vec<String> = {
            let mut state = self.lock();
            state.out = None;
            state.replies.clear();
            state.asked.drain().map(|(id, _)| id).collect()
        };
        for id in asked {
            self.resolved(id, Decision::Expired);
        }
    }

    fn message(&self, message: Value) {
        let method = message.get("method").and_then(Value::as_str);
        let params = message.get("params").unwrap_or(&Value::Null);
        match (method, message.get("id")) {
            (Some("session/request_permission"), Some(id)) if self.ours(params) => self.permission(id.clone(), params),
            (Some(_), Some(id)) => self.send(json!({"jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "Method not found"}})),
            (None, Some(id)) => {
                let answer = id.as_u64().and_then(|id| self.lock().replies.remove(&id));
                if let Some(answer) = answer {
                    let _ = answer.send(message);
                }
            }
            (Some(_), None) if self.ours(params) => self.update(params.get("update").unwrap_or(&Value::Null)),
            _ => {}
        }
    }

    fn ours(&self, params: &Value) -> bool {
        let state = self.lock();
        state.session.is_some() && params.get("sessionId").and_then(Value::as_str) == state.session.as_deref()
    }

    fn send(&self, line: Value) {
        if let Some(out) = &self.lock().out {
            let _ = out.send(line);
        }
    }

    /// A permission request becomes the log's approval, under its tool call's id.
    fn permission(&self, rpc: Value, params: &Value) {
        let call = params.get("toolCall").unwrap_or(&Value::Null);
        let Some(id) = call.get("toolCallId").and_then(Value::as_str) else {
            return;
        };
        let raw = call.get("rawInput").cloned().unwrap_or(Value::Null);
        let (tool, input) = match raw.get("variant").and_then(Value::as_str) {
            Some("Bash") => ("Bash".to_string(), json!({"command": raw.get("command")})),
            _ => {
                let name = call.pointer("/_meta/x.ai~1tool/name").or_else(|| call.get("kind"));
                (name.and_then(Value::as_str).unwrap_or("tool").to_string(), raw.clone())
            }
        };
        let description = raw
            .get("description")
            .or_else(|| call.get("title"))
            .and_then(Value::as_str)
            .map(String::from);
        let options = params
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.lock().asked.insert(
            id.to_string(),
            Asked {
                rpc,
                tool: tool.clone(),
                options,
                answered: None,
                elsewhere: false,
            },
        );
        self.emit(WbEvent::Approval {
            request_id: id.to_string(),
            tool_use_id: Some(id.to_string()),
            tool,
            input: crate::session_log::sync_input(input),
            description,
            suggestions: vec![],
            parent: None,
        });
    }

    /// One of the session's updates: how its open requests ended.
    fn update(&self, update: &Value) {
        let call = update
            .get("tool_call_id")
            .or_else(|| update.get("toolCallId"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("interaction_resolved") => {
                let mut state = self.lock();
                let Some(asked) = state.asked.get_mut(&call) else {
                    return;
                };
                match asked.answered {
                    Some(decision) => {
                        state.asked.remove(&call);
                        drop(state);
                        self.resolved(call, decision);
                    }
                    None => asked.elsewhere = true,
                }
            }
            Some("tool_call_update") => {
                let decision = match update.get("status").and_then(Value::as_str) {
                    Some("in_progress" | "completed") => Decision::Allow,
                    Some(_) => Decision::Deny,
                    None => return,
                };
                let taken = {
                    let mut state = self.lock();
                    let elsewhere = state.asked.get(&call).is_some_and(|asked| asked.elsewhere);
                    elsewhere && state.asked.remove(&call).is_some()
                };
                if taken {
                    self.resolved(call, decision);
                }
            }
            Some("turn_completed") => {
                let open: Vec<String> = self.lock().asked.drain().map(|(id, _)| id).collect();
                for id in open {
                    self.resolved(id, Decision::Expired);
                }
            }
            _ => {}
        }
    }

    fn resolved(&self, request_id: String, decision: Decision) {
        self.emit(WbEvent::ApprovalResolved {
            request_id,
            decision,
            message: None,
        });
    }

    async fn perform_action(&self, action: Action) -> Result<(), String> {
        let (session, out) = {
            let state = self.lock();
            match (&state.session, &state.out) {
                (Some(session), Some(out)) => (session.clone(), out.clone()),
                _ => return Err("Grok's session is not joined yet".into()),
            }
        };
        match action {
            Action::Send { text } => {
                let params = json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]});
                let answer = self.request(&out, "session/prompt", params)?;
                if let Ok(Ok(answer)) = tokio::time::timeout(REFUSAL, answer).await {
                    ok(answer)?;
                }
                self.emit(WbEvent::notice(notices::SENT));
                Ok(())
            }
            // A notification: Grok refuses `session/cancel` as a request. Nothing to stop is no error.
            Action::Stop => {
                out.send(json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}))
                    .map_err(|_| "Grok's client stopped".to_string())?;
                self.emit(WbEvent::notice(notices::STOPPED));
                Ok(())
            }
            Action::Approve {
                request_id, decision, ..
            } => self.approve(&out, &request_id, decision),
            // The session's model option: Grok answers with the options it now has, or refuses a model it lacks.
            Action::Model { model } => {
                let params = json!({"sessionId": session, "configId": "model", "value": model});
                ok(self.call(&out, "session/set_config_option", params).await?)?;
                self.emit(WbEvent::notice(notices::model_notice(&model)));
                Ok(())
            }
        }
    }

    fn approve(&self, out: &mpsc::UnboundedSender<Value>, request_id: &str, decision: Decision) -> Result<(), String> {
        if decision == Decision::Expired {
            return Err("An expired answer is never sent.".into());
        }
        let (rpc, tool, option, decision) = {
            let mut state = self.lock();
            let asked = state
                .asked
                .get_mut(request_id)
                .filter(|asked| asked.answered.is_none() && !asked.elsewhere)
                .ok_or(GONE)?;
            // Grok's "always" options reject a command for good or approve everything from now on: the phone's "for
            // this session" is neither, so it allows once.
            let (kind, decision) = match decision {
                Decision::Deny => ("reject_once", Decision::Deny),
                _ => ("allow_once", Decision::Allow),
            };
            let option = option_for(&asked.options, kind).ok_or("Grok offered no such answer.")?;
            asked.answered = Some(decision);
            (asked.rpc.clone(), asked.tool.clone(), option, decision)
        };
        let reply = json!({"jsonrpc": "2.0", "id": rpc,
            "result": {"outcome": {"outcome": "selected", "optionId": option}}});
        if out.send(reply).is_err() {
            if let Some(asked) = self.lock().asked.get_mut(request_id) {
                asked.answered = None;
            }
            return Err("Grok's client stopped".into());
        }
        self.emit(WbEvent::notice(notices::approval_notice(&tool, decision, false)));
        Ok(())
    }
}

/// The option of `kind` that answers once: `allow-once` or `reject-once` by name, else the first of its kind.
fn option_for(options: &[Value], kind: &str) -> Option<String> {
    let id = |option: &Value| option.get("optionId").and_then(Value::as_str).map(String::from);
    let of_kind: Vec<&Value> = options
        .iter()
        .filter(|option| option.get("kind").and_then(Value::as_str) == Some(kind))
        .collect();
    let named = kind.replace('_', "-");
    of_kind
        .iter()
        .find(|option| id(option).as_deref() == Some(named.as_str()))
        .or(of_kind.first())
        .and_then(|option| id(option))
}

/// A JSON-RPC answer's result, or its error's message and the reason Grok gives in `data`, such as
/// "Invalid params: unknown model id".
fn ok(answer: Value) -> Result<Value, String> {
    match answer.get("error") {
        Some(error) => {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Grok refused the request");
            Err(match error.get("data").and_then(Value::as_str) {
                Some(reason) => format!("{message}: {reason}"),
                None => message.to_string(),
            })
        }
        None => Ok(answer.get("result").cloned().unwrap_or(Value::Null)),
    }
}

async fn write_lines(mut write: Box<dyn AsyncWrite + Send + Unpin>, mut lines: mpsc::UnboundedReceiver<Value>) {
    while let Some(line) = lines.recv().await {
        let mut bytes = line.to_string().into_bytes();
        bytes.push(b'\n');
        if write.write_all(&bytes).await.is_err() || write.flush().await.is_err() {
            return;
        }
    }
}

impl Performer for Control {
    fn ready(&self) -> bool {
        self.lock().out.is_some()
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, action: Action) -> Performed<'a> {
        Box::pin(self.perform_action(action))
    }
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
