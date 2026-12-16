//! `nexus __agent`: the session's agent with no screen, for programs (the desktop's Code workbench). One
//! JSON object a line each way: the same loop, tools and approvals as agent mode, driven by the lines that come in.
//!
//! In (stdin):
//! - `{"type":"prompt","text":"…","model":"…","images":[{data,name}]}`: start a turn (`model` and `images` optional).
//! - `{"type":"decide","decision":"allow"|"always"|"deny"}`: answer the approval the agent waits on.
//! - `{"type":"approvals","level":"read-only"|"ask"|"auto-edit"|"auto"}`: what runs without asking. `read-only`
//!   (Plan only) refuses edits, commands, memory writes, and MCP calls. Changing approvals clears "always" answers.
//! - `{"type":"stop"}`: stop the running turn. `{"type":"reset"}`: forget the conversation.
//!
//! Out (stdout): `ready` first; then for each turn `delta` (text), `tool` (a tool that ran), `approve` (a question
//! that waits for `decide`), `spent` (a step's cost) and `done` or `error`; `budget` after a turn. With `--session <id>`
//! the conversation is kept in a file under the CLI's folder, so a later run with the same id goes on with it.
//!
//! - `--fork`: go on from a copy of that conversation, under a new id; the one at `--session` stays as it is.
//! - `--rewind <n>`: keep only its first `n` messages. `done` says how many there are (`messages`), so a program can
//!   come back to the end of any turn.
//!
//! `ready` names the session (`session`), a fork's new id included, and the protocol these lines follow (`protocol`).
//!
//! - `--handshake`: print `{"type":"handshake","protocol":<n>,"version":"…"}` and exit, before any sign-in or request.
//!   The desktop runs it to check that a `nexus` can be its agent ([`PROTOCOL`]): the JavaScript CLI and older builds
//!   print no such line.
//!
//! The model may hand part of a turn to a subagent (the `agent` tool): `task` lines say it `started` (with its
//! `description` and `prompt`) and how it ended (`completed` or `failed`, with its `result`), and its tools' `tool`
//! lines name it as their `parent`.
//!
//! - `--mcp-config=<json>`: MCP servers whose tools the agent may call (`mcp.rs`). A call asks first, as a command
//!   does, unless its name is in `--allowedTools=<a,b>` or approvals are `auto`. `ready` lists a server that did not
//!   start in `notes`.
//!
//! The program says what it is in `NEXUS_AGENT_HOST` (`desktop` for Nexus for desktop), so the agent is told where it
//! runs and what that place shows (`prompt.rs`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::mcp::Mcp;
use super::prompt::Host;
use super::tools::{Action, Ask, Decision};
use super::{Control, Task, Work};
use crate::tui::turn::{Gateway, TurnEvent};

/// The version of the lines above. 1: everything this file documents. A change a program would misread takes the next
/// number; a new line or field does not. The desktop's `nexus-workbench` (`nexus_runtime::PROTOCOL`) names the one it
/// drives, and refuses any other.
pub const PROTOCOL: u32 = 1;

/// The answer to `--handshake`: this build's protocol and version.
pub fn handshake() -> Value {
    json!({ "type": "handshake", "protocol": PROTOCOL, "version": crate::VERSION })
}

/// What comes in: a line from the program, or an event of a turn.
enum Message {
    Line(String),
    Closed,
    Event(u64, TurnEvent),
}

/// A conversation of `--session`: its id, its file, and what was said.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub id: String,
    pub file: PathBuf,
    pub history: Vec<Value>,
}

/// The MCP servers of a run, and the tools of theirs that run without asking.
pub struct Servers {
    pub mcp: Arc<Mcp>,
    pub allowed: Vec<String>,
    /// Why a server was left out.
    pub notes: Vec<String>,
}

/// Opens session `id`: as it is, as a copy under a new id (`fork`), and cut back to its first `rewind` messages. A
/// fork or a cut is saved at once, so the next run finds it.
pub fn open(config_path: &Path, id: &str, fork: bool, rewind: Option<usize>) -> Result<Session, String> {
    let file = session_file(config_path, id)?;
    let mut history: Vec<Value> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut session = if fork {
        let id = format!("fork-{}", uuid::Uuid::new_v4());
        let file = session_file(config_path, &id)?;
        Session {
            id,
            file,
            history: Vec::new(),
        }
    } else {
        Session {
            id: id.to_string(),
            file,
            history: Vec::new(),
        }
    };
    let changed = fork || rewind.is_some_and(|keep| keep < history.len());
    if let Some(keep) = rewind {
        history.truncate(keep);
    }
    session.history = history;
    if changed {
        save(Some(&session.file), &Arc::new(Mutex::new(session.history.clone())));
    }
    Ok(session)
}

/// Where the conversations of `--session` are kept: one JSON file each, beside the CLI's config.
pub fn session_file(config_path: &Path, id: &str) -> Result<PathBuf, String> {
    let valid =
        !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err("a session id is letters, digits, - and _ (at most 128)".into());
    }
    let folder = config_path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    Ok(folder.join("agent-sessions").join(format!("{id}.json")))
}

/// Serve the agent on `input` and `output` until the input ends. `gateway` signs in; `default_model` is the model a
/// prompt that names none uses; `host` is the program that drives it.
// Eight things that have nothing in common: a struct for them would only name the list again.
#[allow(clippy::too_many_arguments)]
pub fn serve(
    gateway: Gateway,
    default_model: String,
    workspace: PathBuf,
    host: Host,
    memory: Option<Arc<nexus_agent_memory::tools::Session>>,
    session: Option<Session>,
    servers: Option<Servers>,
    input: impl BufRead + Send + 'static,
    mut output: impl Write,
) -> std::io::Result<()> {
    let (mcp, allowed, notes) = match servers {
        Some(Servers { mcp, allowed, notes }) => (Some(mcp), allowed, notes),
        None => (None, Vec::new(), Vec::new()),
    };
    let (id, file, saved) = match session {
        Some(Session { id, file, history }) => (Some(id), Some(file), history),
        None => (None, None, Vec::new()),
    };
    let history = Arc::new(Mutex::new(saved));
    let (messages, received) = mpsc::channel::<Message>();
    let lines = messages.clone();
    std::thread::spawn(move || {
        for line in input.lines() {
            let Ok(line) = line else { break };
            if lines.send(Message::Line(line)).is_err() {
                return;
            }
        }
        let _ = lines.send(Message::Closed);
    });
    // The turns' events come in on the same channel as the lines.
    let (events, turn_events) = mpsc::channel::<(u64, TurnEvent)>();
    std::thread::spawn(move || {
        for (turn, event) in turn_events {
            if messages.send(Message::Event(turn, event)).is_err() {
                return;
            }
        }
    });

    let mut say = |value: Value| -> std::io::Result<()> {
        writeln!(output, "{value}")?;
        output.flush()
    };
    let count = history.lock().map_or(0, |history| history.len());
    say(json!({
        "type": "ready",
        "version": crate::VERSION,
        "protocol": PROTOCOL,
        "workspace": workspace.display().to_string(),
        "session": id,
        "messages": count,
        "notes": notes,
    }))?;

    let mut running: Option<(u64, Sender<Decision>, Arc<AtomicBool>)> = None;
    let mut asking: Option<Ask> = None;
    let (mut always_edits, mut always_commands) = (false, false);
    // Named tools can run under `auto` or an "always" answer. `read_only` refuses all calls that need approval.
    let mut auto = false;
    let mut read_only = false;
    let mut always_tools: Vec<String> = Vec::new();
    let mut turns = 0u64;
    let mut closed = false;
    loop {
        let Ok(message) = received.recv_timeout(Duration::from_millis(200)) else {
            if closed && running.is_none() {
                return Ok(());
            }
            continue;
        };
        match message {
            Message::Closed => {
                // The program went away: stop what runs, and end once it has.
                closed = true;
                if let Some((_, decide, stop)) = &running {
                    stop.store(true, Ordering::Relaxed);
                    let _ = decide.send(Decision::Deny);
                } else {
                    return Ok(());
                }
            }
            Message::Line(line) => {
                let Ok(command) = serde_json::from_str::<Value>(&line) else {
                    say(json!({ "type": "error", "message": "a line is one JSON object" }))?;
                    continue;
                };
                match command.get("type").and_then(Value::as_str).unwrap_or("") {
                    "prompt" if running.is_some() => {
                        say(json!({ "type": "error", "message": "a turn is running: stop it or wait for done" }))?;
                    }
                    "prompt" => {
                        let text = command.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                        if text.trim().is_empty() {
                            say(json!({ "type": "error", "message": "the prompt is empty" }))?;
                            continue;
                        }
                        turns += 1;
                        let (decide, decisions) = mpsc::channel();
                        let stop = Arc::new(AtomicBool::new(false));
                        running = Some((turns, decide, stop.clone()));
                        let model = command.get("model").and_then(Value::as_str).filter(|m| !m.is_empty());
                        let images = command
                            .get("images")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let work = Work {
                            gateway: gateway.clone(),
                            model: model.map_or_else(|| default_model.clone(), String::from),
                            workspace: workspace.clone(),
                            host,
                            memory: memory.clone(),
                            history: history.clone(),
                            mcp: mcp.clone(),
                        };
                        super::spawn(work, text, images, turns, events.clone(), Control { decisions, stop });
                        say(json!({ "type": "started", "turn": turns }))?;
                    }
                    "decide" => {
                        let decision = match command.get("decision").and_then(Value::as_str) {
                            Some("allow") => Decision::Allow,
                            Some("always") => Decision::Always,
                            _ => Decision::Deny,
                        };
                        if let (Some(ask), Some((_, decide, _))) = (asking.take(), &running) {
                            if decision == Decision::Always {
                                match ask {
                                    Ask::Edit { .. } => always_edits = true,
                                    Ask::Run { .. } => always_commands = true,
                                    Ask::Tool { name, .. } => always_tools.push(name),
                                }
                            }
                            let _ = decide.send(decision);
                        }
                    }
                    "approvals" => {
                        let level = command.get("level").and_then(Value::as_str);
                        always_tools.clear();
                        auto = level == Some("auto");
                        read_only = level == Some("read-only");
                        if read_only
                            && asking.take().is_some()
                            && let Some((_, decide, _)) = &running
                        {
                            let _ = decide.send(Decision::Deny);
                        }
                        (always_edits, always_commands) = match level {
                            Some("auto") => (true, true),
                            Some("auto-edit") => (true, false),
                            _ => (false, false),
                        };
                    }
                    "stop" => {
                        asking = None;
                        if let Some((_, decide, stop)) = &running {
                            stop.store(true, Ordering::Relaxed);
                            let _ = decide.send(Decision::Deny);
                        }
                    }
                    "reset" if running.is_some() => {
                        say(json!({ "type": "error", "message": "a turn is running: stop it before a reset" }))?;
                    }
                    "reset" => {
                        if let Ok(mut history) = history.lock() {
                            history.clear();
                        }
                        if let Some(file) = &file {
                            let _ = std::fs::remove_file(file);
                        }
                    }
                    other => say(json!({ "type": "error", "message": format!("unknown type {other:?}") }))?,
                }
            }
            Message::Event(turn, event) => {
                let current = running.as_ref().is_some_and(|(id, _, _)| *id == turn);
                match event {
                    TurnEvent::Delta(text) if current => say(json!({ "type": "delta", "turn": turn, "text": text }))?,
                    TurnEvent::Tool(action) if current => {
                        say(json!({ "type": "tool", "turn": turn, "tool": action_json(&action) }))?;
                    }
                    TurnEvent::Task { id, task } if current => say(match task {
                        Task::Started {
                            description, prompt, ..
                        } => json!({ "type": "task", "turn": turn,
                            "task": { "id": id, "state": "started", "description": description, "prompt": prompt } }),
                        Task::Tool(action) => {
                            json!({ "type": "tool", "turn": turn, "parent": id, "tool": action_json(&action) })
                        }
                        Task::Finished { result, error, .. } => json!({ "type": "task", "turn": turn,
                            "task": { "id": id, "state": if error { "failed" } else { "completed" }, "result": result } }),
                    })?,
                    // A stopped turn's question needs no answer: the stop already says no.
                    TurnEvent::Approve(ask) if current => {
                        let allowed = match &ask {
                            Ask::Edit { .. } => always_edits,
                            Ask::Run { .. } => always_commands,
                            Ask::Tool { name, .. } => auto || allowed.contains(name) || always_tools.contains(name),
                        };
                        match &running {
                            Some((_, decide, _)) if read_only => {
                                let _ = decide.send(Decision::Deny);
                            }
                            Some((_, decide, _)) if allowed => {
                                let _ = decide.send(Decision::Allow);
                            }
                            _ => {
                                say(json!({ "type": "approve", "turn": turn, "ask": ask_json(&ask) }))?;
                                asking = Some(ask);
                            }
                        }
                    }
                    TurnEvent::Spent(cost) if current => {
                        say(json!({ "type": "spent", "turn": turn, "cost_usd": cost }))?
                    }
                    TurnEvent::Finished(result) if current => {
                        running = None;
                        asking = None;
                        save(file.as_deref(), &history);
                        let messages = history.lock().map_or(0, |history| history.len());
                        match result {
                            Ok(summary) => say(json!({
                                "type": "done",
                                "turn": turn,
                                "model": summary.model,
                                "cost_usd": summary.cost_usd,
                                "steps": summary.steps,
                                "stopped": summary.stopped,
                                "messages": messages,
                            }))?,
                            Err(error) => say(json!({
                                "type": "error",
                                "turn": turn,
                                "message": error.message,
                                "hint": error.hint,
                            }))?,
                        }
                        if closed {
                            return Ok(());
                        }
                    }
                    TurnEvent::Budget(left) => say(json!({ "type": "budget", "left": left }))?,
                    _ => {}
                }
            }
        }
    }
}

/// Keep the conversation for the next run with the same `--session`.
fn save(file: Option<&Path>, history: &Arc<Mutex<Vec<Value>>>) {
    let (Some(file), Ok(history)) = (file, history.lock()) else {
        return;
    };
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Ok(text) = serde_json::to_string(&*history) {
        let _ = std::fs::write(file, text);
    }
}

/// What a tool did, as the program reads it.
pub fn action_json(action: &Action) -> Value {
    match action {
        Action::Read { path, lines } => json!({ "kind": "read", "path": path, "lines": lines }),
        Action::Listed { path, entries } => json!({ "kind": "list", "path": path, "entries": entries }),
        Action::Searched { pattern, matches } => json!({ "kind": "search", "pattern": pattern, "matches": matches }),
        Action::Edited {
            path,
            added,
            removed,
            diff,
            created,
        } => json!({
            "kind": if *created { "create" } else { "edit" },
            "path": path,
            "added": added,
            "removed": removed,
            "diff": diff,
        }),
        Action::Ran { command, exit, output } => {
            json!({ "kind": "run", "command": command, "exit": exit, "output": output })
        }
        Action::Planned { steps } => json!({
            "kind": "plan",
            "steps": steps.iter().map(|(step, status)| json!({ "step": step, "status": status })).collect::<Vec<_>>(),
        }),
        Action::Called {
            name,
            input,
            output,
            error,
        } => {
            json!({ "kind": "call", "name": name, "input": serde_json::from_str::<Value>(input).unwrap_or(Value::Null),
            "output": output, "error": error })
        }
        // A read of the knowledge base goes out as a `call`, a kind every program of protocol 1 shows by the tool's
        // name. A kind of its own would be misread by an app from before it, as a tool that failed.
        Action::Docs { topic, text } => json!({ "kind": "call", "name": super::knowledge::TOOL,
            "input": { "topic": topic }, "output": text, "error": false }),
        Action::Failed { what, error } => json!({ "kind": "failed", "what": what, "error": error }),
    }
}

/// What the agent asks before it runs, as the program reads it.
pub fn ask_json(ask: &Ask) -> Value {
    match ask {
        Ask::Edit { path, diff } => json!({ "kind": "edit", "path": path, "diff": diff }),
        Ask::Run { command } => json!({ "kind": "run", "command": command }),
        Ask::Tool { name, input } => json!({ "kind": "tool", "name": name,
            "input": serde_json::from_str::<Value>(input).unwrap_or(Value::Null) }),
    }
}

#[cfg(test)]
#[path = "stdio_tests.rs"]
mod tests;
