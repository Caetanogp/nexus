//! Test fakes for a relayed call, shared by every place's tests: ears that never hear (the tests type the turns), and a
//! voice that records what it is told. No audio plays.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{AppContext as _, Context, Entity, Window};

use super::pane::Senses;
use super::speaker::Speaker;
use super::{Hearing, VoicePane};

/// Ears that open and never hear.
pub struct Quiet;

impl Senses for Quiet {
    fn hear(&self) -> Hearing {
        let (out, events) = futures::channel::mpsc::unbounded();
        std::mem::forget(out);
        Hearing { events, _stop: None }
    }

    fn ask(&self, _: nexus_desktop_models::agent::Call) -> nexus_desktop_models::agent::Stream {
        panic!("a relayed call asks no agent API")
    }
}

#[derive(Default)]
struct Log {
    lines: Vec<String>,
    open: bool,
}

/// A voice that records each utterance: `speak: …`, `more: …`, `close` and `stop`. It speaks until its utterance is
/// closed or stopped, then ends at once.
#[derive(Clone, Default)]
pub struct Recorder(Rc<RefCell<Log>>);

impl Recorder {
    /// What the voice was told, in order.
    pub fn lines(&self) -> Vec<String> {
        self.0.borrow().lines.clone()
    }

    /// The words it was given to say, in order, `speak` and `more` alike.
    pub fn words(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter_map(|line| {
                line.strip_prefix("speak: ")
                    .or_else(|| line.strip_prefix("more: "))
                    .map(String::from)
            })
            .collect()
    }
}

impl Speaker for Recorder {
    fn speak(&mut self, text: &str) -> bool {
        let mut log = self.0.borrow_mut();
        log.lines.push(format!("speak: {text}"));
        log.open = true;
        true
    }

    fn more(&mut self, text: &str) {
        self.0.borrow_mut().lines.push(format!("more: {text}"));
    }

    fn close(&mut self) {
        let mut log = self.0.borrow_mut();
        log.lines.push("close".into());
        log.open = false;
    }

    fn stop(&mut self) {
        let mut log = self.0.borrow_mut();
        log.lines.push("stop".into());
        log.open = false;
    }

    fn speaking(&self) -> bool {
        self.0.borrow().open
    }
}

/// A relayed call's pane in `place`, whose first turn `words` was asked: the call waits for turn 1's answer. Nobody
/// listens to its events, so the turn goes nowhere: the test feeds its answer.
pub fn relayed_pane<T: 'static>(
    place: &'static str,
    words: &str,
    window: &mut Window,
    cx: &mut Context<T>,
) -> (Entity<VoicePane>, Recorder) {
    let voice = Recorder::default();
    let speaker = voice.clone();
    let pane = cx.new(|cx| VoicePane::for_place(Rc::new(Quiet), Box::new(speaker), place, window, cx));
    pane.update(cx, |pane, cx| pane.type_words(words, cx));
    (pane, voice)
}

/// The person's message at event `seq`, in a transcript.
pub fn user(seq: i64, text: &str) -> nexus_desktop_models::code_blocks::Block {
    nexus_desktop_models::code_blocks::Block::User {
        seq,
        at: 0,
        text: text.into(),
        from: None,
        rewound: false,
        images: 0,
        image_data: Vec::new(),
    }
}

/// A turn's end at event `seq`.
pub fn turn(seq: i64, status: nexus_workbench::event::TurnStatus) -> nexus_desktop_models::code_blocks::Block {
    nexus_desktop_models::code_blocks::Block::Turn {
        seq,
        at: 0,
        status,
        duration_ms: 0,
        cost_usd: None,
        tokens: 0,
        model: None,
        agent: None,
        reverted: false,
    }
}

/// A tool call whose output holds words the voice must never say.
pub fn tool(name: &str) -> nexus_desktop_models::code_blocks::Block {
    nexus_desktop_models::code_blocks::Block::Tool {
        call_id: format!("call-{name}"),
        name: name.into(),
        summary: "cargo test".into(),
        error: None,
        edit: None,
        images: Vec::new(),
        call: Box::new(nexus_desktop_models::code_blocks::ToolCall {
            id: format!("call-{name}"),
            input: serde_json::json!({ "command": "cargo test" }),
            output: Some(nexus_desktop_models::code_blocks::ToolOutput {
                text: "test result: FAILED. 3 passed; 1 failed.".into(),
                ..Default::default()
            }),
        }),
    }
}

/// An approval card, unanswered unless `answer` is given.
pub fn approval(
    id: &str,
    summary: &str,
    answer: Option<nexus_workbench::event::Decision>,
) -> nexus_desktop_models::code_blocks::Block {
    nexus_desktop_models::code_blocks::Block::Approval {
        request_id: id.into(),
        tool: "Bash".into(),
        summary: summary.into(),
        description: None,
        input: serde_json::Value::Null,
        suggestions: Vec::new(),
        answer,
        moved: false,
        message: None,
    }
}
