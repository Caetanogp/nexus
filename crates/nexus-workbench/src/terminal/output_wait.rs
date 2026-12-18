//! How a terminal call waits for a command's output.
//!
//! Each tool call costs the agent one model request, and each request reads the whole conversation again. So an
//! agent's call waits until the command ends, its wait ends, the read is full, or the command went quiet after it
//! printed something. Claude Code's own Bash tool and Codex's `exec_command` work the same way. `terminal_run` waits
//! too, so a short command takes one call, not a run and a read.
//!
//! The person's window reads with no wait and gets each byte as it comes.

use std::{sync::Arc, time::Duration};

use serde_json::{Value, json};

use super::{Execution, watch};

/// The longest wait a call may ask for. It stays well under the tool timeout (`orchestra::TOOL_TIMEOUT`).
pub(crate) const MAX_WAIT_MS: u64 = 120_000;
/// How long `terminal_run` waits when the agent gives no `wait_ms` (set at the tool boundary, `tools::call`).
pub(crate) const RUN_WAIT_MS: u64 = 30_000;
/// The most output one call returns when the agent gives no `max_bytes`.
pub(crate) const DEFAULT_MAX_BYTES: u64 = 16_384;
/// A command that printed and then stays quiet this long may wait for input: the call returns what it has.
const QUIET_MS: u64 = 5_000;
const POLL: Duration = Duration::from_millis(25);

/// What a read asks for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReadAsk {
    pub after: u64,
    pub max: usize,
    pub wait_ms: u64,
}

impl ReadAsk {
    /// `after`, `max_bytes` and `wait_ms` from a call's arguments, each clamped.
    pub(crate) fn of(args: &Value) -> ReadAsk {
        ReadAsk {
            after: args.get("after").and_then(Value::as_u64).unwrap_or(0),
            max: args
                .get("max_bytes")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_MAX_BYTES)
                .clamp(1, 65_536) as usize,
            wait_ms: args
                .get("wait_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(MAX_WAIT_MS),
        }
    }
}

/// Include output in the initial response for an agent run with a positive wait.
pub(super) async fn run_view(
    entry: &Arc<Execution>,
    args: &Value,
    still_valid: impl Fn() -> bool,
) -> Result<Value, String> {
    let ask = ReadAsk {
        after: 0,
        ..ReadAsk::of(args)
    };
    let waits = {
        let state = entry.state();
        // A command can exit before this check. The reader returns its buffered output immediately.
        !state.watch.requested && !state.keep_running && state.info.started_at.is_some()
    };
    if !waits || ask.wait_ms == 0 {
        return Ok(json!(entry.view(false)));
    }

    let mut read = read(entry, false, ask, still_valid).await?;
    let mut view = read["terminal"].take();
    for key in ["output", "next", "end", "hasMore", "truncated", "idleMs"] {
        view[key] = read[key].take();
    }
    Ok(view)
}

/// When a waiting read returns: the person's window returns on the first byte, an agent's call when one of the
/// module's rules says so.
pub(crate) fn done(
    human: bool,
    unread: usize,
    max: usize,
    active: bool,
    idle_ms: Option<u64>,
    timed_out: bool,
) -> bool {
    if !active || timed_out {
        return true;
    }
    if human {
        return unread > 0;
    }
    unread >= max || (unread > 0 && idle_ms.is_some_and(|idle| idle >= QUIET_MS))
}

/// Reads `entry` as `ask` says, waiting as [`done`] says. `still_valid` is checked after each pause: a false ends the
/// read with `terminal_not_found`.
pub(crate) async fn read(
    entry: &Arc<Execution>,
    human: bool,
    ask: ReadAsk,
    still_valid: impl Fn() -> bool,
) -> Result<Value, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ask.wait_ms);
    // Declared before `state`, so it drops after the state lock is released on every return.
    let mut reader = (!human).then(|| watch::ReaderGuard::new(entry.clone()));
    loop {
        {
            let mut state = entry.state();
            if !human && state.info.private && !state.info.result_shared {
                return Err("terminal_private: The person paused output sharing.".into());
            }
            let reviewed = !human && state.info.private;
            let end = if reviewed {
                state.reviewed.cursor
            } else {
                state.output.cursor
            };
            let active = matches!(state.info.status.as_str(), "starting" | "running" | "awaitingUser");
            let unread = end.saturating_sub(ask.after) as usize;
            let timed_out = tokio::time::Instant::now() >= deadline;
            if done(human, unread, ask.max, active, state.idle_ms(), timed_out) {
                let (bytes, next, truncated) = if reviewed {
                    state.reviewed.read(ask.after, ask.max)
                } else {
                    state.output.read(ask.after, ask.max)
                };
                if !human {
                    state.info.agent_cursor = next;
                    if !active {
                        state.watch.saw_end();
                    }
                }
                let kind = if reviewed {
                    "reviewed_summary"
                } else if state.info.restored || state.info.route != "workbench" {
                    "history_only"
                } else {
                    "process_output"
                };
                let terminal = if human {
                    state.info.clone()
                } else {
                    state.info.for_agent()
                };
                return Ok(json!({
                    "terminal": terminal,
                    "output": String::from_utf8_lossy(&bytes),
                    "bytes": bytes,
                    "next": next,
                    "end": end,
                    "hasMore": next < end,
                    "truncated": truncated,
                    "idleMs": state.idle_ms(),
                    "outputKind": kind,
                }));
            }
            if let Some(reader) = reader.as_mut() {
                reader.arm(&mut state);
            }
        }
        tokio::time::sleep(POLL).await;
        if !still_valid() {
            return Err("terminal_not_found".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_run_returns_buffered_output_after_the_command_exits() {
        let terminals = super::super::tests::test_terminals("scope", &["thread"]);
        let args = json!({"command": "printf done; exit 3", "request_id": "fast", "wait_ms": 5000, "max_bytes": 2});
        let entry = terminals
            .stage("scope", "thread", std::env::temp_dir(), &args)
            .expect("stage command");
        {
            let mut state = entry.state();
            state.info.started_at = Some(1);
            state.output.push(b"done");
            state.info.status = "failed".into();
            state.info.exit_code = Some(3);
        }

        let view = run_view(&entry, &args, || panic!("exited command must return without waiting"))
            .await
            .expect("run response");
        assert_eq!(view["id"], entry.info().id);
        assert_eq!(view["status"], "failed");
        assert_eq!(view["exitCode"], 3);
        assert_eq!(view["output"], "do");
        assert_eq!(view["next"], 2);
        assert_eq!(view["end"], 4);
        assert_eq!(view["hasMore"], true);
        assert_eq!(view["truncated"], false);
        assert_eq!(entry.info().agent_cursor, 2);
    }

    #[test]
    fn the_persons_read_returns_on_the_first_byte() {
        assert!(done(true, 1, 16_384, true, Some(0), false));
        assert!(!done(true, 0, 16_384, true, None, false));
    }

    #[test]
    fn an_agents_read_waits_for_the_end_a_full_read_or_quiet_output() {
        // Output is still coming: wait.
        assert!(!done(false, 10, 16_384, true, Some(100), false));
        // The command ended, or the wait did.
        assert!(done(false, 10, 16_384, false, None, false));
        assert!(done(false, 0, 16_384, true, None, true));
        // A full read.
        assert!(done(false, 16_384, 16_384, true, Some(0), false));
        // Printed, then quiet: it may wait for input.
        assert!(done(false, 10, 16_384, true, Some(QUIET_MS), false));
        // Quiet with nothing printed yet: a slow build, keep waiting.
        assert!(!done(false, 0, 16_384, true, Some(QUIET_MS * 3), false));
    }

    #[test]
    fn a_read_ask_clamps_its_numbers() {
        let ask = ReadAsk::of(&json!({"after": 5, "max_bytes": 1_000_000, "wait_ms": 10_000_000}));
        assert_eq!((ask.after, ask.max, ask.wait_ms), (5, 65_536, MAX_WAIT_MS));
        let ask = ReadAsk::of(&json!({}));
        assert_eq!((ask.after, ask.max as u64, ask.wait_ms), (0, DEFAULT_MAX_BYTES, 0));
    }
}

#[cfg(all(test, unix))]
mod run_tests {
    use serde_json::json;

    use super::super::pager_tests::workbench;

    /// A short command answers in its own call; a command that prints for longer than a read's first byte is read
    /// whole in one call.
    #[tokio::test]
    async fn a_run_returns_its_output_and_a_read_waits_for_the_end() {
        let wb = workbench("auto");
        let run = wb
            .terminal(
                "pager",
                "run",
                json!({"command":"printf done; exit 3", "request_id":"one", "wait_ms":5000}),
                false,
            )
            .await
            .expect("run");
        assert_eq!(run["output"], "done");
        assert_eq!(run["exitCode"], 3);
        assert_eq!(run["hasMore"], false);

        let run = wb
            .terminal(
                "pager",
                "run",
                json!({"command":"for i in 1 2 3; do printf $i; sleep 0.2; done", "request_id":"two", "wait_ms":0}),
                false,
            )
            .await
            .expect("run without a wait");
        assert!(run.get("output").is_none(), "{run}");
        let read = wb
            .terminal("pager", "read", json!({"id":run["id"], "wait_ms":5000}), false)
            .await
            .expect("read");
        assert_eq!(read["output"], "123");
        assert_eq!(read["terminal"]["status"], "completed");
    }
}
