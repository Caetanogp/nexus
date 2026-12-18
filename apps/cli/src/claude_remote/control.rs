//! The run's side of phone control: the approvals Claude Code's permission hooks hand over, the turn's state, and the
//! terminal's input. It is the run's [`Performer`]: a phone's message is typed into the terminal, Stop ends the turn
//! (through a waiting approval's hook, else with Esc) and waits until Claude Code has, and an approval answers the
//! waiting hook.
//!
//! The person at the computer and the phone see each approval at once: Claude Code shows its own dialog while the hook
//! waits, and takes the first answer. The phone's answer goes only while the person has not started answering at the
//! computer. Once they press a key in the dialog, the phone's answer waits for theirs, and the call's result in the
//! transcript closes the approval.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use nexus_workbench::event::{Decision, PLAN_TOOL, PermissionSuggestion, QUESTION_TOOL, WbEvent};
use nexus_workbench::session_sync::control::{Action, notices};
use nexus_workbench::session_sync::control_loop::Performer;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc::UnboundedSender;

use super::hook;
use super::keys::Keys;
use super::transcript::{Seen, Transcript};
use crate::session_log::Performed;

/// How long the terminal takes a paste before its Enter, and an Esc before the next key.
const SETTLE: Duration = Duration::from_millis(100);

const WITHDRAWN: &str = "That request was already answered, or Claude Code withdrew it.";
const ANSWERING: &str = "Someone is answering this request at the computer.";
const ENDED: &str = "The terminal session has ended.";
const DENIED: &str = "The person denied this from their phone.";
const DECLINED: &str = "The person declined to answer from their phone.";
const STOPPED_HERE: &str = "The person stopped this turn from their phone.";
const NOT_STOPPED: &str = "Claude Code did not stop the turn. Stop it at the computer.";

/// How long Stop waits for Claude Code to end the turn after Esc.
const STOPPING: Duration = Duration::from_secs(5);
/// How often Stop reads the transcript meanwhile.
const STOP_POLL: Duration = Duration::from_millis(100);

/// How the run answers one hook call.
pub enum Answer {
    /// At once. None: nothing to print, so Claude Code goes on as usual.
    Now(Option<Value>),
    /// Once the phone or the person answers: the approval's id, and where its answer comes. None: nothing to print.
    Later(String, mpsc::Receiver<Option<Value>>),
}

/// Whether the person is answering an approval at the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Local {
    No,
    /// They pressed a key in its dialog.
    Touched,
    /// They pressed Enter, a digit, Esc or Ctrl-C in it: the dialog has closed, and the result tells how.
    Decided,
}

struct Asked {
    id: String,
    tool: String,
    input: Value,
    suggestions: Vec<PermissionSuggestion>,
    /// Claude's tool call, once the transcript shows it.
    call: Option<String>,
    local: Local,
    reply: mpsc::Sender<Option<Value>>,
}

#[derive(Default)]
struct State {
    /// A turn runs: from the person's prompt to Claude Code's Stop or the person's interrupt.
    running: bool,
    /// Open approvals, oldest first: Claude Code shows their dialogs in this order.
    asked: Vec<Asked>,
    transcript: Option<Transcript>,
}

impl State {
    /// A dialog is on the screen: an approval the person has not closed at the computer.
    fn dialog(&self) -> bool {
        self.asked.iter().any(|asked| asked.local != Local::Decided)
    }

    /// A turn runs, or a dialog waits in it.
    fn busy(&self) -> bool {
        self.running || self.dialog()
    }
}

/// The terminal's input: its writer, and the person's keys on their way to it.
struct Input {
    writer: Box<dyn Write + Send>,
    keys: Keys,
}

struct Shared {
    state: Mutex<State>,
    input: Mutex<Option<Input>>,
    events: Mutex<Option<UnboundedSender<WbEvent>>>,
    /// Claude's TUI has bracketed paste on (`CSI ? 2004 h`).
    paste: AtomicBool,
    /// The hook socket listens.
    serving: AtomicBool,
    /// A hook reached the run: Claude Code's session started (past its trust dialog) and runs the run's hooks.
    hooked: AtomicBool,
    /// Claude Code's terminal ended: the session ended, and takes no more commands.
    ended: AtomicBool,
    /// How long Stop waits for the turn to end ([`STOPPING`]; shorter in tests).
    stopping: Duration,
}

/// The run's phone control. Clones share it.
#[derive(Clone)]
pub struct Control(Arc<Shared>);

impl Default for Control {
    fn default() -> Self {
        Control::stopping_within(STOPPING)
    }
}

impl Control {
    /// A control whose Stop waits `stopping` for the turn to end.
    fn stopping_within(stopping: Duration) -> Self {
        Control(Arc::new(Shared {
            state: Mutex::default(),
            input: Mutex::new(None),
            events: Mutex::new(None),
            paste: AtomicBool::new(false),
            serving: AtomicBool::new(false),
            hooked: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            stopping,
        }))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Control {
    /// Where the run's live events go: the session log's thread.
    pub fn attach_events(&self, events: UnboundedSender<WbEvent>) {
        *lock(&self.0.events) = Some(events);
    }

    fn emit(&self, event: WbEvent) {
        if let Some(events) = lock(&self.0.events).as_ref() {
            let _ = events.send(event);
        }
    }

    /// The hook socket listens, or stopped.
    pub fn serving(&self, on: bool) {
        self.0.serving.store(on, Ordering::SeqCst);
    }

    /// The terminal runs, and `writer` is its input.
    pub fn terminal(&self, writer: Box<dyn Write + Send>) {
        *lock(&self.0.input) = Some(Input {
            writer,
            keys: Keys::default(),
        });
    }

    /// The terminal ended: nothing more is typed, every open approval expires, and the session reads as ended.
    pub fn closed(&self) {
        self.0.ended.store(true, Ordering::SeqCst);
        lock(&self.0.input).take();
        self.expire_all();
    }

    /// Claude's TUI turned bracketed paste on or off.
    pub fn paste(&self, on: bool) {
        self.0.paste.store(on, Ordering::SeqCst);
    }

    /// The person's keys: noted, then passed to the terminal.
    pub fn typed(&self, bytes: &[u8]) -> std::io::Result<()> {
        let mut input = lock(&self.0.input);
        let Some(input) = input.as_mut() else {
            return Ok(());
        };
        {
            let mut state = lock(&self.0.state);
            let dialog = state.dialog();
            let pressed = input.keys.feed(bytes, dialog);
            if dialog
                && pressed.key
                && let Some(asked) = state.asked.iter_mut().find(|asked| asked.local != Local::Decided)
            {
                asked.local = if pressed.decisive {
                    Local::Decided
                } else {
                    Local::Touched
                };
            }
        }
        input.writer.write_all(bytes)?;
        input.writer.flush()
    }

    /// One hook call from Claude Code.
    pub fn hook(&self, input: &Value) -> Answer {
        let event = input.get("hook_event_name").and_then(Value::as_str).unwrap_or_default();
        self.0.hooked.store(true, Ordering::SeqCst);
        if let Some(path) = input
            .get("transcript_path")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
        {
            let mut state = lock(&self.0.state);
            // `/clear` starts another conversation, with another transcript.
            if state
                .transcript
                .as_ref()
                .is_none_or(|known| known.path() != std::path::Path::new(path))
            {
                state.transcript = Some(Transcript::new(path.into()));
            }
        }
        match event {
            "UserPromptSubmit" => lock(&self.0.state).running = true,
            "Stop" | "StopFailure" => {
                self.pass();
                lock(&self.0.state).running = false;
                self.expire_all();
            }
            // In "don't ask" mode Claude Code shows no dialog and denies at once. The hook leaves it so.
            "PermissionRequest" if input.get("permission_mode").and_then(Value::as_str) != Some("dontAsk") => {
                return self.ask(input);
            }
            _ => {}
        }
        Answer::Now(None)
    }

    /// A permission request becomes the session's approval, which the phone can answer.
    fn ask(&self, input: &Value) -> Answer {
        let tool = input
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let tool_input = input.get("tool_input").cloned().unwrap_or(Value::Null);
        let suggestions: Vec<PermissionSuggestion> = input
            .get("permission_suggestions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|raw| PermissionSuggestion {
                kind: raw.get("type").and_then(Value::as_str).unwrap_or_default().into(),
                label: nexus_workbench::claude::suggestion_label(raw),
                raw: raw.clone(),
            })
            .collect();
        let id = format!("claude-hook-{}", uuid::Uuid::new_v4().simple());
        let (reply, answer) = mpsc::channel();
        lock(&self.0.state).asked.push(Asked {
            id: id.clone(),
            tool: tool.clone(),
            input: tool_input.clone(),
            suggestions: suggestions.clone(),
            call: None,
            local: Local::No,
            reply,
        });
        self.pass();
        let call = lock(&self.0.state)
            .asked
            .iter()
            .find(|asked| asked.id == id)
            .and_then(|asked| asked.call.clone());
        self.emit(WbEvent::Approval {
            request_id: id.clone(),
            tool_use_id: call,
            tool,
            description: tool_input
                .get("description")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(String::from),
            input: tool_input,
            suggestions,
            parent: input
                .get("agent_id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(String::from),
        });
        Answer::Later(id, answer)
    }

    /// Reads what the transcript added: a call's result closes its approval, and an interrupt ends the turn.
    pub fn pass(&self) {
        let mut closed = Vec::new();
        {
            let mut state = lock(&self.0.state);
            let Some(mut transcript) = state.transcript.take() else {
                return;
            };
            let seen = transcript.read();
            // A call that already has its result is an earlier one, never an open approval's.
            let finished: Vec<&str> = seen
                .iter()
                .filter_map(|seen| match seen {
                    Seen::Result { id, .. } => Some(id.as_str()),
                    _ => None,
                })
                .collect();
            for seen in &seen {
                match seen {
                    Seen::Call { id, tool, input } if !finished.contains(&id.as_str()) => {
                        if let Some(asked) = state
                            .asked
                            .iter_mut()
                            .find(|asked| asked.call.is_none() && asked.tool == *tool && asked.input == *input)
                        {
                            asked.call = Some(id.clone());
                        }
                    }
                    Seen::Call { .. } => {}
                    Seen::Result { id, denied } => {
                        if let Some(at) = state.asked.iter().position(|asked| asked.call.as_ref() == Some(id)) {
                            let decision = if *denied { Decision::Deny } else { Decision::Allow };
                            closed.push((state.asked.remove(at), decision));
                        }
                    }
                    Seen::Interrupted => state.running = false,
                }
            }
            let taken: Vec<String> = state.asked.iter().filter_map(|asked| asked.call.clone()).collect();
            for asked in state.asked.iter_mut().filter(|asked| asked.call.is_none()) {
                asked.call = transcript.call(&asked.tool, &asked.input, &|id| taken.iter().any(|t| t == id));
            }
            state.transcript = Some(transcript);
        }
        for (asked, decision) in closed {
            self.close(asked, decision);
        }
    }

    /// The run reads the transcript at each pass while it needs to: an approval is open, or a turn runs.
    pub fn watching(&self) -> bool {
        let state = lock(&self.0.state);
        state.running || !state.asked.is_empty()
    }

    /// The hook ended with no answer: Claude Code gave up on it (the turn ended, or its time ran out).
    pub fn gone(&self, id: &str) {
        self.pass();
        let asked = {
            let mut state = lock(&self.0.state);
            let at = state.asked.iter().position(|asked| asked.id == id);
            at.map(|at| state.asked.remove(at))
        };
        if let Some(asked) = asked {
            self.close(asked, Decision::Expired);
        }
    }

    /// Closes an approval that was answered elsewhere, or that nobody answered: its hook prints nothing.
    fn close(&self, asked: Asked, decision: Decision) {
        let _ = asked.reply.send(None);
        self.emit(WbEvent::ApprovalResolved {
            request_id: asked.id,
            decision,
            message: None,
        });
    }

    fn expire_all(&self) {
        let open = std::mem::take(&mut lock(&self.0.state).asked);
        for asked in open {
            self.close(asked, Decision::Expired);
        }
    }

    /// The phone's answer to an approval, unless the person answered first or is answering now.
    fn approve(
        &self,
        request_id: &str,
        decision: Decision,
        message: Option<String>,
        answers: Option<Map<String, Value>>,
    ) -> Result<(), String> {
        let (asked, answer, decision) = {
            let mut state = lock(&self.0.state);
            let at = state
                .asked
                .iter()
                .position(|asked| asked.id == request_id)
                .ok_or(WITHDRAWN)?;
            if state.asked[at].local != Local::No {
                return Err(ANSWERING.into());
            }
            let (answer, decision) = decide(&state.asked[at], decision, message.as_deref(), answers.as_ref())?;
            (state.asked.remove(at), answer, decision)
        };
        let remembered = decision == Decision::AllowSession;
        if asked.reply.send(Some(answer)).is_err() {
            self.close(asked, Decision::Expired);
            return Err(WITHDRAWN.into());
        }
        self.emit(WbEvent::notice(notices::approval_notice(
            &asked.tool,
            decision,
            remembered,
        )));
        self.emit(WbEvent::ApprovalResolved {
            request_id: asked.id,
            decision,
            message,
        });
        Ok(())
    }

    /// Types the phone's message into Claude's prompt box and sends it, unless the person has a draft there or a
    /// dialog is open. Claude Code takes a message during a turn too, after the turn's current step.
    fn send(&self, text: &str) -> Result<(), String> {
        self.type_line(text, notices::SENT.to_string())
    }

    /// Types `/model <id>` as the person would at the computer. A turn that runs would take it as a message, so the
    /// change waits for the turn to end.
    fn model(&self, model: &str) -> Result<(), String> {
        if lock(&self.0.state).running {
            return Err("Claude Code is working. Change the model once its turn ends.".into());
        }
        // Claude Code's `/model` also saves the model as the default for new sessions: the notice says so.
        let notice = format!(
            "{} Also your default for new Claude Code sessions.",
            notices::model_notice(model)
        );
        self.type_line(&format!("/model {model}"), notice)
    }

    /// Types one line into Claude's prompt box and presses Enter. `notice` goes to the session first.
    fn type_line(&self, text: &str, notice: String) -> Result<(), String> {
        let text = clean(text);
        if text.trim().is_empty() {
            return Err("The message is empty.".into());
        }
        let mut input = lock(&self.0.input);
        let input = input.as_mut().ok_or(ENDED)?;
        // Before its session starts, Claude Code may show its trust dialog, which Enter would answer.
        if !self.0.hooked.load(Ordering::SeqCst) {
            return Err("Claude Code is still starting. Send it again in a moment.".into());
        }
        let paste = self.0.paste.load(Ordering::SeqCst);
        if input.keys.draft {
            return Err("Someone is typing a message at the computer. Send yours once they have sent theirs.".into());
        }
        if lock(&self.0.state).dialog() {
            return Err("Claude Code is asking something at the computer. Answer it first.".into());
        }
        if !paste && text.contains('\n') {
            return Err("This terminal session takes one line at a time now.".into());
        }
        self.emit(WbEvent::notice(notice));
        let typed = if paste {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text
        };
        let ended = |_| ENDED.to_string();
        input.writer.write_all(typed.as_bytes()).map_err(ended)?;
        input.writer.flush().map_err(ended)?;
        // The person's keys wait meanwhile, so none lands between the message and its Enter.
        std::thread::sleep(SETTLE);
        input.writer.write_all(b"\r").map_err(ended)?;
        input.writer.flush().map_err(ended)
    }

    /// Stops the turn, and says so only once Claude Code has. Nothing to stop is no error.
    ///
    /// An approval on the screen that the person has not touched stops the turn through its hook: denied, with
    /// `interrupt`. No key is typed. Otherwise a running turn gets Esc, as at the computer, and Stop waits for the
    /// transcript's interrupt or Claude Code's Stop hook. A turn that runs on is an error, so the phone never shows a
    /// stopped turn that still runs.
    fn stop(&self) -> Result<(), String> {
        if lock(&self.0.input).is_none() {
            return Ok(());
        }
        if self.interrupt_approval() {
            return self.stopped();
        }
        if !self.typing_esc()? {
            return self.stopped();
        }
        let deadline = std::time::Instant::now() + self.0.stopping;
        let mut again = true;
        loop {
            std::thread::sleep(STOP_POLL);
            self.pass();
            if !lock(&self.0.state).busy() || self.0.ended.load(Ordering::SeqCst) {
                return self.stopped();
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return Err(NOT_STOPPED.into());
            }
            // One more Esc halfway: a menu in Claude Code's prompt box can take the first.
            if again && left < self.0.stopping / 2 {
                again = false;
                self.typing_esc()?;
            }
        }
    }

    /// The turn stopped: its approvals close, and the session says so.
    fn stopped(&self) -> Result<(), String> {
        lock(&self.0.state).running = false;
        self.expire_all();
        self.emit(WbEvent::notice(notices::STOPPED));
        Ok(())
    }

    /// Answers the approval on the screen with deny and interrupt, when the person has not touched it. True when the
    /// hook took the answer: Claude Code then ends the turn.
    fn interrupt_approval(&self) -> bool {
        let asked = {
            let mut state = lock(&self.0.state);
            let Some(at) = state.asked.iter().position(|asked| asked.local != Local::Decided) else {
                return false;
            };
            if state.asked[at].local != Local::No {
                return false;
            }
            state.asked.remove(at)
        };
        if asked.reply.send(Some(hook::interrupt(STOPPED_HERE))).is_err() {
            self.close(asked, Decision::Expired);
            return false;
        }
        self.emit(WbEvent::ApprovalResolved {
            request_id: asked.id,
            decision: Decision::Deny,
            message: Some(STOPPED_HERE.into()),
        });
        true
    }

    /// Presses Esc while a turn runs or a dialog is open. False when nothing runs: at an idle prompt, Esc would clear
    /// the person's draft.
    fn typing_esc(&self) -> Result<bool, String> {
        let mut input = lock(&self.0.input);
        let Some(input) = input.as_mut() else {
            return Ok(false);
        };
        let running = lock(&self.0.state).busy();
        if running {
            input.writer.write_all(b"\x1b").map_err(|_| ENDED.to_string())?;
            input.writer.flush().map_err(|_| ENDED.to_string())?;
            std::thread::sleep(SETTLE);
        }
        Ok(running)
    }

    /// Applies one phone command. It may wait a moment for the terminal, so the performer runs it off the runtime.
    pub(super) fn run(&self, action: Action) -> Result<(), String> {
        match action {
            Action::Send { text } => self.send(&text),
            Action::Stop => self.stop(),
            Action::Model { model } => self.model(&model),
            Action::Approve {
                request_id,
                decision,
                message,
                answers,
            } => self.approve(&request_id, decision, message, answers),
        }
    }
}

impl Performer for Control {
    /// The terminal and the hook socket are up, and Claude Code's session runs the run's hooks.
    fn ready(&self) -> bool {
        self.0.serving.load(Ordering::SeqCst) && self.0.hooked.load(Ordering::SeqCst) && lock(&self.0.input).is_some()
    }
    /// Claude Code's terminal ended, or the run did.
    fn ended(&self) -> bool {
        self.0.ended.load(Ordering::SeqCst)
    }
    fn perform<'a>(&'a self, _: &'a str, _: Option<i64>, action: Action) -> Performed<'a> {
        let control = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || control.run(action))
                .await
                .unwrap_or_else(|_| Err("The terminal session could not take that command.".into()))
        })
    }
}

/// The hook's answer for the phone's decision, and the decision the session records.
fn decide(
    asked: &Asked,
    decision: Decision,
    message: Option<&str>,
    answers: Option<&Map<String, Value>>,
) -> Result<(Value, Decision), String> {
    let question = asked.tool == QUESTION_TOOL;
    match decision {
        Decision::Expired => Err("An expired answer is never sent.".into()),
        Decision::Deny => {
            let words = message
                .map(str::trim)
                .filter(|words| !words.is_empty())
                .unwrap_or(if question { DECLINED } else { DENIED });
            Ok((hook::deny(words), Decision::Deny))
        }
        Decision::Allow | Decision::AllowSession => {
            if question && answers.is_none_or(Map::is_empty) {
                return Err("Answer Claude's question first.".into());
            }
            let remember = match decision {
                Decision::AllowSession => session_rule(&asked.suggestions),
                _ => None,
            };
            let input = (question || asked.tool == PLAN_TOOL || answers.is_some()).then_some(&asked.input);
            let decision = if remember.is_some() {
                Decision::AllowSession
            } else {
                Decision::Allow
            };
            Ok((hook::allow(input, answers, remember.as_ref()), decision))
        }
    }
}

/// The rule a phone's "Allow for this session" keeps, as the desktop picks it for Claude Code
/// (`session_sync/control/answer.rs`): its first allow suggestion for this session (an `acceptEdits` mode at most),
/// else its first `addRules` allow suggestion, kept for this session instead of the settings file it names. Never a
/// settings file and never "everything, without asking". None allows once.
fn session_rule(suggestions: &[PermissionSuggestion]) -> Option<Value> {
    let allows = |raw: &Value| raw.get("behavior").and_then(Value::as_str) != Some("deny");
    let kind = |raw: &Value| raw.get("type").and_then(Value::as_str).map(str::to_string);
    let session = suggestions.iter().map(|suggestion| &suggestion.raw).find(|raw| {
        raw.get("destination").and_then(Value::as_str) == Some("session")
            && allows(raw)
            && match kind(raw).as_deref() {
                Some("setMode") => raw.get("mode").and_then(Value::as_str) == Some("acceptEdits"),
                Some("addRules" | "addDirectories") => true,
                _ => false,
            }
    });
    if let Some(raw) = session {
        return Some(raw.clone());
    }
    suggestions
        .iter()
        .map(|suggestion| &suggestion.raw)
        .find(|raw| kind(raw).as_deref() == Some("addRules") && allows(raw))
        .map(|raw| {
            let mut rule = raw.clone();
            rule["destination"] = json!("session");
            rule
        })
}

/// The phone's text with no control characters but new lines and tabs, so it cannot press keys.
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
