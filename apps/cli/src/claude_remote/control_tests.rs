use std::io::Write;
use std::sync::{Arc, Mutex};

use nexus_workbench::event::{Decision, WbEvent};
use nexus_workbench::session_sync::control::Action;
use nexus_workbench::session_sync::control_loop::Performer as _;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use super::{Answer, Control};

/// The terminal's input, kept for the test to read.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Vec<u8>>>);

impl Write for Screen {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("screen").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Screen {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().expect("screen"))
    }
}

struct Run {
    control: Control,
    screen: Screen,
    events: mpsc::UnboundedReceiver<WbEvent>,
}

fn run() -> Run {
    run_with(Control::default())
}

fn run_with(control: Control) -> Run {
    let (tx, events) = mpsc::unbounded_channel();
    control.attach_events(tx);
    let screen = Screen::default();
    control.terminal(Box::new(screen.clone()));
    control.paste(true);
    control.serving(true);
    control.hook(&json!({"hook_event_name": "SessionStart", "source": "startup"}));
    Run {
        control,
        screen,
        events,
    }
}

impl Run {
    fn events(&mut self) -> Vec<WbEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            out.push(event);
        }
        out
    }

    /// A permission hook call: its approval's id, and where its answer comes.
    fn ask(&mut self, tool: &str, input: Value) -> (String, std::sync::mpsc::Receiver<Option<Value>>) {
        let call = json!({"hook_event_name": "PermissionRequest", "tool_name": tool, "tool_input": input,
        "permission_suggestions": [
            {"type": "addRules", "rules": [{"toolName": tool, "ruleContent": "npm test:*"}],
             "behavior": "allow", "destination": "localSettings"}
        ]});
        match self.control.hook(&call) {
            Answer::Later(id, answer) => (id, answer),
            Answer::Now(_) => panic!("a permission waits"),
        }
    }

    fn approve(&self, id: &str, decision: Decision, answers: Option<Map<String, Value>>) -> Result<(), String> {
        self.control.run(Action::Approve {
            request_id: id.into(),
            decision,
            message: None,
            answers,
        })
    }
}

fn send(text: &str) -> Action {
    Action::Send { text: text.into() }
}

#[test]
fn a_phone_message_is_pasted_then_sent() {
    let mut run = run();
    run.control.run(send("fix the tests\nthen push")).expect("sent");
    assert_eq!(
        run.screen.take(),
        b"\x1b[200~fix the tests\nthen push\x1b[201~\r".to_vec()
    );
    assert!(matches!(&run.events()[..], [WbEvent::Notice { text, .. }] if text == "Your phone sent a message."));
}

#[test]
fn a_phone_message_cannot_press_keys() {
    let run = run();
    run.control.run(send("hi\x1b[201~\x1b[A\x03 there\r\n")).expect("sent");
    assert_eq!(run.screen.take(), b"\x1b[200~hi[201~[A there\n\x1b[201~\r".to_vec());
}

#[test]
fn a_message_waits_for_the_person_s_draft() {
    let run = run();
    run.control.typed(b"half a thought").expect("typed");
    run.screen.take();
    let refused = run.control.run(send("from the phone")).expect_err("refused");
    assert!(refused.contains("typing"), "{refused}");
    assert!(run.screen.take().is_empty(), "nothing is typed over the draft");
    run.control.typed(b"\r").expect("sent");
    run.control.run(send("from the phone")).expect("sent now");
}

#[test]
fn a_message_waits_while_a_dialog_is_open() {
    let mut run = run();
    let (id, _answer) = run.ask("Bash", json!({"command": "npm test"}));
    let refused = run.control.run(send("go on")).expect_err("refused");
    assert!(refused.contains("asking"), "{refused}");
    run.approve(&id, Decision::Allow, None).expect("answered");
    run.control.run(send("go on")).expect("sent now");
}

#[test]
fn a_message_waits_for_claude_code_s_session_to_start() {
    let control = Control::default();
    let screen = Screen::default();
    control.terminal(Box::new(screen.clone()));
    control.paste(true);
    // Before its session starts, Enter could answer Claude Code's trust dialog.
    let starting = control.run(send("hi")).expect_err("still starting");
    assert!(starting.contains("starting"), "{starting}");
    assert!(screen.take().is_empty());
}

#[test]
fn without_bracketed_paste_a_message_is_typed_and_takes_one_line() {
    let run = run();
    run.control.paste(false);
    let lines = run.control.run(send("one\ntwo")).expect_err("one line");
    assert!(lines.contains("one line"), "{lines}");
    assert!(run.screen.take().is_empty());
    run.control.run(send("one line")).expect("typed");
    assert_eq!(run.screen.take(), b"one line\r".to_vec());
}

#[test]
fn a_model_change_types_the_model_command_once_the_turn_ends() {
    let mut run = run();
    let transcript = TempTranscript::new();
    run.control
        .hook(&json!({"hook_event_name": "UserPromptSubmit", "transcript_path": transcript.path()}));
    let model = || Action::Model {
        model: "claude-sonnet-5-5".into(),
    };
    let working = run.control.run(model()).expect_err("a turn runs");
    assert!(working.contains("working"), "{working}");
    assert!(
        run.screen.take().is_empty(),
        "a running turn would take it as a message"
    );
    run.control.hook(&json!({"hook_event_name": "Stop"}));
    run.control.run(model()).expect("typed");
    assert_eq!(
        run.screen.take(),
        b"\x1b[200~/model claude-sonnet-5-5\x1b[201~\r".to_vec()
    );
    assert!(
        run.events()
            .iter()
            .any(|event| matches!(event, WbEvent::Notice { text, .. }
                if text.contains("claude-sonnet-5-5") && text.contains("default for new Claude Code sessions")))
    );
}

const STOPPED: &str = "Your phone stopped the turn.";

fn stopped_notices(events: &[WbEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, WbEvent::Notice { text, .. } if text == STOPPED))
        .count()
}

/// A transcript in its own folder, gone with the test.
struct TempTranscript(std::path::PathBuf);

impl TempTranscript {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("nexus-claude-stop-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("t.jsonl"), "").expect("transcript");
        TempTranscript(dir)
    }
    fn path(&self) -> std::path::PathBuf {
        self.0.join("t.jsonl")
    }
}

impl Drop for TempTranscript {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn stop_presses_esc_and_says_stopped_once_claude_code_ends_the_turn() {
    let mut run = run();
    run.control.run(Action::Stop).expect("nothing to stop is no error");
    assert!(
        run.screen.take().is_empty(),
        "Esc at an idle prompt would clear a draft"
    );
    let transcript = TempTranscript::new();
    run.control
        .hook(&json!({"hook_event_name": "UserPromptSubmit", "transcript_path": transcript.path()}));
    run.control.pass();
    // Claude Code writes its interrupt once it has the Esc.
    let screen = run.screen.clone();
    let path = transcript.path();
    let claude = std::thread::spawn(move || {
        while !screen.0.lock().expect("screen").contains(&0x1b) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let line = json!({"type": "user", "message": {"content": "[Request interrupted by user]"}});
        std::fs::write(&path, format!("{line}\n")).expect("interrupt");
    });
    run.control.run(Action::Stop).expect("stopped");
    claude.join().expect("claude");
    assert_eq!(run.screen.take(), b"\x1b".to_vec());
    assert_eq!(stopped_notices(&run.events()), 2);
    run.control.run(Action::Stop).expect("stopped already");
    assert!(run.screen.take().is_empty());
}

#[test]
fn a_turn_that_runs_on_is_never_reported_stopped() {
    let mut run = run_with(Control::stopping_within(std::time::Duration::from_millis(400)));
    run.control
        .hook(&json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"}));
    let refused = run.control.run(Action::Stop).expect_err("still running");
    assert!(refused.contains("did not stop"), "{refused}");
    assert_eq!(run.screen.take(), b"\x1b\x1b".to_vec(), "Esc, then once more");
    assert_eq!(stopped_notices(&run.events()), 0);
    // Claude Code's Stop hook ends the turn later; the next Stop has nothing to stop.
    run.control.hook(&json!({"hook_event_name": "Stop"}));
    run.control.run(Action::Stop).expect("nothing to stop");
    assert!(run.screen.take().is_empty());
}

#[test]
fn stop_denies_the_approval_on_the_screen_and_interrupts_the_turn() {
    let mut run = run();
    let (id, answer) = run.ask("Bash", json!({"command": "rm -rf build"}));
    let (later, later_answer) = run.ask("Bash", json!({"command": "npm test"}));
    run.events();
    run.control.run(Action::Stop).expect("stopped");
    assert!(run.screen.take().is_empty(), "no key is typed");
    assert_eq!(
        answer.recv().expect("the hook ends"),
        Some(
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {
            "behavior": "deny", "message": "The person stopped this turn from their phone.", "interrupt": true}}})
        )
    );
    assert_eq!(
        later_answer.recv().expect("the hook ends"),
        None,
        "the turn's other approvals close"
    );
    let events = run.events();
    assert!(events.iter().any(|event| matches!(event,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Deny, .. } if *request_id == id)));
    assert!(events.iter().any(|event| matches!(event,
        WbEvent::ApprovalResolved { request_id, decision: Decision::Expired, .. } if *request_id == later)));
    assert_eq!(stopped_notices(&events), 1);
}

#[test]
fn stop_presses_esc_for_an_approval_the_person_is_answering() {
    let mut run = run_with(Control::stopping_within(std::time::Duration::from_millis(200)));
    run.control
        .hook(&json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"}));
    let (_, answer) = run.ask("Bash", json!({"command": "rm -rf build"}));
    run.control.typed(b"\x1b[B").expect("typed");
    run.screen.take();
    run.events();
    // No transcript tells the turn ended here, so Stop says it did not.
    run.control.run(Action::Stop).expect_err("not confirmed");
    assert!(
        run.screen.take().starts_with(b"\x1b"),
        "the person's dialog gets Esc, not the hook"
    );
    assert!(answer.try_recv().is_err(), "the hook still waits for the person");
}

#[test]
fn an_approval_becomes_the_session_s_and_the_phone_allows_it_once() {
    let mut run = run();
    let (id, answer) = run.ask("Bash", json!({"command": "npm test", "description": "Run the tests"}));
    let events = run.events();
    let Some(WbEvent::Approval {
        request_id,
        tool,
        input,
        description,
        suggestions,
        ..
    }) = events.first()
    else {
        panic!("an approval: {events:?}");
    };
    assert_eq!((request_id, tool.as_str()), (&id, "Bash"));
    assert_eq!(input["command"], "npm test");
    assert_eq!(description.as_deref(), Some("Run the tests"));
    assert_eq!(suggestions[0].label, "Always allow Bash(npm test:*) in this project");
    run.approve(&id, Decision::Allow, None).expect("allowed");
    // An unchanged input sent back would be checked against the ask rules again.
    assert_eq!(
        answer.recv().expect("the hook's answer"),
        Some(json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}}))
    );
    let events = run.events();
    assert!(matches!(&events[0], WbEvent::Notice { text, .. } if text == "Your phone allowed Bash."));
    assert!(matches!(
        &events[1],
        WbEvent::ApprovalResolved {
            decision: Decision::Allow,
            ..
        }
    ));
    let again = run.approve(&id, Decision::Deny, None).expect_err("answered already");
    assert!(again.contains("already answered"), "{again}");
}

#[test]
fn allow_for_this_session_keeps_the_rule_for_this_session_only() {
    let run = &mut run();
    let (id, answer) = run.ask("Bash", json!({"command": "npm test"}));
    run.approve(&id, Decision::AllowSession, None).expect("allowed");
    let answer = answer.recv().expect("answer").expect("a decision");
    assert_eq!(
        answer.pointer("/hookSpecificOutput/decision/updatedPermissions"),
        Some(
            &json!([{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test:*"}],
            "behavior": "allow", "destination": "session"}])
        )
    );
}

#[test]
fn the_phone_answers_claude_s_question_with_its_input() {
    let run = &mut run();
    let questions = json!({"questions": [{"question": "Which framework?", "header": "Framework",
        "options": [{"label": "React"}, {"label": "Vue"}], "multiSelect": false}]});
    let (id, answer) = run.ask("AskUserQuestion", questions.clone());
    let unanswered = run.approve(&id, Decision::Allow, None).expect_err("no answers");
    assert!(unanswered.contains("question"), "{unanswered}");
    let answers: Map<String, Value> = [("Which framework?".to_string(), json!("React"))].into_iter().collect();
    run.approve(&id, Decision::Allow, Some(answers)).expect("answered");
    let mut expected = questions;
    expected["answers"] = json!({"Which framework?": "React"});
    assert_eq!(
        answer.recv().expect("answer").expect("a decision"),
        json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
            "decision": {"behavior": "allow", "updatedInput": expected}}})
    );
    assert!(run.events().iter().any(|event| matches!(event,
        WbEvent::Notice { text, .. } if text == "Your phone answered the question.")));
}

#[test]
fn a_denial_tells_claude_why() {
    let run = &mut run();
    let (id, answer) = run.ask("Bash", json!({"command": "rm -rf /"}));
    run.control
        .run(Action::Approve {
            request_id: id,
            decision: Decision::Deny,
            message: Some("use the build script".into()),
            answers: None,
        })
        .expect("denied");
    assert_eq!(
        answer.recv().expect("answer"),
        Some(json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
            "decision": {"behavior": "deny", "message": "use the build script"}}}))
    );
}

#[test]
fn the_first_answer_wins_the_person_at_the_computer_answers_first() {
    let mut run = run();
    let (first, first_answer) = run.ask("Bash", json!({"command": "npm test"}));
    let (second, second_answer) = run.ask("Edit", json!({"file_path": "a.rs"}));
    // The person moves in the first dialog: the phone's answer to it waits for theirs.
    run.control.typed(b"\x1b[B").expect("typed");
    let waiting = run
        .approve(&first, Decision::Allow, None)
        .expect_err("the person is answering");
    assert!(waiting.contains("at the computer"), "{waiting}");
    // Enter closes it, and the next dialog shows: the phone can still answer that one.
    run.control.typed(b"\r").expect("typed");
    run.approve(&second, Decision::Deny, None)
        .expect("the phone answers the next one");
    assert!(second_answer.recv().expect("the hook's answer").is_some());
    assert!(
        first_answer.try_recv().is_err(),
        "the person's answer is Claude Code's own"
    );
    // The keys answered dialogs, so the prompt box holds no draft.
    run.events();
    run.control.run(send("hi")).expect("sent");
}

#[test]
fn the_transcript_closes_an_approval_the_person_answered() {
    let dir = std::env::temp_dir().join(format!("nexus-claude-control-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("t.jsonl");
    let line = |value: Value| format!("{value}\n");
    std::fs::write(
        &path,
        line(json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "npm test"}},
            {"type": "tool_use", "id": "toolu_2", "name": "Bash", "input": {"command": "rm -rf build"}}]}})),
    )
    .expect("transcript");
    let mut run = run();
    run.control
        .hook(&json!({"hook_event_name": "UserPromptSubmit", "transcript_path": path}));
    let (allowed, allowed_answer) = run.ask("Bash", json!({"command": "npm test"}));
    let (denied, _) = run.ask("Bash", json!({"command": "rm -rf build"}));
    let events = run.events();
    assert!(events.iter().any(|event| matches!(event,
        WbEvent::Approval { request_id, tool_use_id: Some(call), .. } if *request_id == allowed && call == "toolu_1")));
    let mut file = std::fs::OpenOptions::new().append(true).open(&path).expect("open");
    file.write_all(
        line(json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"},
            {"type": "tool_result", "tool_use_id": "toolu_2", "is_error": true,
             "content": "The user doesn't want to proceed with this tool use."}]}}))
        .as_bytes(),
    )
    .expect("append");
    run.control.pass();
    assert_eq!(allowed_answer.recv().expect("the hook ends"), None);
    let resolved: Vec<(String, Decision)> = run
        .events()
        .into_iter()
        .filter_map(|event| match event {
            WbEvent::ApprovalResolved {
                request_id, decision, ..
            } => Some((request_id, decision)),
            _ => None,
        })
        .collect();
    assert_eq!(resolved, vec![(allowed, Decision::Allow), (denied, Decision::Deny)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_interrupt_in_the_transcript_ends_the_turn() {
    let dir = std::env::temp_dir().join(format!("nexus-claude-control-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("t.jsonl");
    std::fs::write(&path, "").expect("transcript");
    let run = run();
    run.control
        .hook(&json!({"hook_event_name": "UserPromptSubmit", "transcript_path": path}));
    run.control.pass();
    std::fs::write(
        &path,
        format!(
            "{}\n",
            json!({"type": "user", "message": {"content": "[Request interrupted by user]"}})
        ),
    )
    .expect("interrupt");
    run.control.pass();
    run.control.run(Action::Stop).expect("nothing to stop");
    assert!(run.screen.take().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn in_dont_ask_mode_claude_code_denies_as_before() {
    let mut run = run();
    let call = json!({"hook_event_name": "PermissionRequest", "permission_mode": "dontAsk", "tool_name": "Bash",
        "tool_input": {"command": "ls"}});
    assert!(matches!(run.control.hook(&call), Answer::Now(None)));
    assert!(run.events().is_empty(), "no approval for the phone");
}

#[test]
fn a_hook_that_went_away_expires_its_approval() {
    let mut run = run();
    let (id, _) = run.ask("Bash", json!({"command": "sleep 100"}));
    run.events();
    run.control.gone(&id);
    assert!(matches!(
        &run.events()[..],
        [WbEvent::ApprovalResolved {
            decision: Decision::Expired,
            ..
        }]
    ));
    assert!(run.approve(&id, Decision::Allow, None).is_err());
}

#[test]
fn the_performer_is_ready_only_while_the_terminal_and_the_socket_are_up() {
    let control = Control::default();
    assert!(!control.ready());
    control.serving(true);
    assert!(!control.ready(), "no terminal yet");
    control.terminal(Box::new(Screen::default()));
    assert!(!control.ready(), "Claude Code's session has not run a hook yet");
    control.hook(&json!({"hook_event_name": "SessionStart", "source": "startup"}));
    assert!(control.ready());
    assert!(!control.ended());
    control.closed();
    assert!(!control.ready());
    assert!(control.ended(), "the session ended: its lease ends, not turns off");
    let ended = control.run(send("hi")).expect_err("ended");
    assert!(ended.contains("ended"), "{ended}");
}

#[test]
fn a_session_that_is_still_starting_is_not_ready_and_has_not_ended() {
    let control = Control::default();
    control.serving(true);
    control.terminal(Box::new(Screen::default()));
    assert!(!control.ready() && !control.ended());
}

#[test]
fn session_rules_never_write_a_settings_file_or_allow_everything() {
    use nexus_workbench::event::PermissionSuggestion;
    let offered = |raws: &[Value]| -> Vec<PermissionSuggestion> {
        raws.iter()
            .map(|raw| PermissionSuggestion {
                kind: raw.get("type").and_then(Value::as_str).unwrap_or("").into(),
                label: String::new(),
                raw: raw.clone(),
            })
            .collect()
    };
    let edits = json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"});
    assert_eq!(super::session_rule(&offered(std::slice::from_ref(&edits))), Some(edits));
    let everything = json!({"type": "setMode", "mode": "bypassPermissions", "destination": "session"});
    let deny =
        json!({"type": "addRules", "rules": [{"toolName": "Bash"}], "behavior": "deny", "destination": "session"});
    assert_eq!(super::session_rule(&offered(&[everything, deny])), None);
}
