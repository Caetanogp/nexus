//! `nexus __claude_hook <socket>`: the command Claude Code runs for the run's hooks (`--settings`). It reads the hook's
//! input on stdin, hands it to the run over the run's private socket as one line, and prints the run's answer line.
//!
//! It fails open to Claude Code's own flow: with no socket (the run ended) or no answer, it prints nothing and exits 0,
//! so Claude Code asks in the terminal as usual. It never allows anything on its own.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde_json::{Map, Value, json};

/// The longest hook input or answer the run takes: a Write call's input holds a whole file.
pub const MAX_LINE: usize = 32 * 1024 * 1024;

/// Runs the hook. Its exit code is always 0: an error must not block Claude Code.
pub fn serve(argv: &[String]) -> i32 {
    let Some(socket) = argv.first() else {
        return 0;
    };
    let mut input = String::new();
    if std::io::stdin()
        .take(MAX_LINE as u64)
        .read_to_string(&mut input)
        .is_err()
    {
        return 0;
    }
    if let Some(answer) = ask(Path::new(socket), &input) {
        let mut out = std::io::stdout();
        let _ = out.write_all(answer.as_bytes());
        let _ = out.flush();
    }
    0
}

/// The run's answer to one hook input, or None: nothing to print. The answer is a JSON object, or nothing.
pub fn ask(socket: &Path, input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    if !input.is_object() {
        return None;
    }
    let mut stream = UnixStream::connect(socket).ok()?;
    let mut line = input.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(stream.take(MAX_LINE as u64))
        .read_line(&mut answer)
        .ok()?;
    let answer: Value = serde_json::from_str(answer.trim()).ok()?;
    answer.is_object().then(|| answer.to_string())
}

/// A PermissionRequest hook's answer: allow. `input`, with `answers` for Claude's questions, goes back only for the
/// tools that need it (`AskUserQuestion`, `ExitPlanMode`): an unchanged input sent back is checked against the ask
/// rules again, which would ask again. `remember`: the permission rule to keep, for "allow for this session".
pub fn allow(input: Option<&Value>, answers: Option<&Map<String, Value>>, remember: Option<&Value>) -> Value {
    let mut decision = json!({"behavior": "allow"});
    if let Some(input) = input {
        let mut updated = input.clone();
        if let (Some(answers), Some(object)) = (answers, updated.as_object_mut()) {
            object.insert("answers".into(), Value::Object(answers.clone()));
        }
        decision["updatedInput"] = updated;
    }
    if let Some(rule) = remember {
        decision["updatedPermissions"] = json!([rule]);
    }
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})
}

/// A PermissionRequest hook's answer: deny, with the words Claude reads.
pub fn deny(message: &str) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
        "decision": {"behavior": "deny", "message": message}}})
}

/// A PermissionRequest hook's answer for the phone's Stop: deny, and end the turn (`interrupt`), as Esc in the dialog
/// does at the computer.
pub fn interrupt(message: &str) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
        "decision": {"behavior": "deny", "message": message, "interrupt": true}}})
}

/// The hooks the run adds with `--settings`: its approvals, the session's start, and the start and end of each turn.
/// Claude Code adds them to the person's own hooks.
pub fn settings(exe: &Path, socket: &Path) -> Value {
    let command = format!(
        "{} __claude_hook {}",
        shell_quote(&exe.to_string_lossy()),
        shell_quote(&socket.to_string_lossy())
    );
    // A permission waits for the person or the phone, as long as the terminal's own dialog does.
    let waits = json!([{"matcher": "*", "hooks": [{"type": "command", "command": command, "timeout": 7 * 24 * 3600}]}]);
    let quick = json!([{"hooks": [{"type": "command", "command": command, "timeout": 10}]}]);
    json!({"hooks": {
        "PermissionRequest": waits,
        "SessionStart": quick,
        "UserPromptSubmit": quick,
        "Stop": quick,
        "StopFailure": quick,
    }})
}

/// `text` as one word for `sh`.
pub fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}
