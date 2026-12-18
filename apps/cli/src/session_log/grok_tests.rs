use serde_json::json;

use super::*;

/// One line of `updates.jsonl`, `micros` after the epoch.
fn line(micros: i64, update: Value) -> Value {
    json!({ "timestamp_us": micros, "method": "session/update", "params": { "sessionId": "s", "update": update } })
}

fn chunk(micros: i64, kind: &str, text: &str) -> Value {
    line(
        micros,
        json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } }),
    )
}

fn completed(micros: i64, stop: &str) -> Value {
    line(
        micros,
        json!({
            "sessionUpdate": "turn_completed", "prompt_id": "p1", "stop_reason": stop,
            "usage": { "inputTokens": 59610, "costUsdTicks": 752520000, "modelUsage": { "grok-4.7": {
                "inputTokens": 59610, "outputTokens": 96, "cachedReadTokens": 29696, "cacheCreationTokens": 0,
                "costUsdTicks": 752520000,
            } } },
        }),
    )
}

fn read(lines: &[Value]) -> (Grok, Logged) {
    let mut grok = Grok::new();
    let mut out = Vec::new();
    for line in lines {
        grok.line(line, 0, &mut out);
    }
    grok.settle(&mut out);
    (grok, out)
}

fn kinds(logged: &Logged) -> Vec<String> {
    logged
        .iter()
        .map(|(_, event)| {
            serde_json::to_value(event).expect("event")["kind"]
                .as_str()
                .expect("kind")
                .to_string()
        })
        .collect()
}

#[test]
fn a_grok_turn_reads_as_prompt_thinking_tool_answer_and_usage() {
    let (_, out) = read(&[
        line(
            1_000,
            json!({ "sessionUpdate": "hook_execution", "event_name": "session_start" }),
        ),
        chunk(2_000_000, "user_message_chunk", "Run mkdir"),
        chunk(3_000_000, "agent_thought_chunk", "The user wants "),
        chunk(3_100_000, "agent_thought_chunk", "a folder."),
        line(
            4_000_000,
            json!({
                "sessionUpdate": "tool_call", "toolCallId": "call-1", "title": "run_terminal_command",
                "rawInput": { "command": "mkdir -p x && echo made" },
                "_meta": { "x.ai/tool": { "name": "run_terminal_command" } },
            }),
        ),
        // Grok's update before the call runs carries no status, and logs nothing.
        line(
            4_100_000,
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call-1", "kind": "execute" }),
        ),
        line(
            4_200_000,
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "call-1", "status": "completed",
                "content": [{ "type": "content", "content": { "type": "text", "text": "made\n" } }],
                "rawOutput": { "output_for_prompt": "exit: 0\nmade\n", "exit_code": 0 },
            }),
        ),
        chunk(5_000_000, "agent_message_chunk", "`made`"),
        completed(6_000_000, "end_turn"),
    ]);
    assert_eq!(
        kinds(&out),
        [
            "user",
            "turnStart",
            "thinking",
            "tool",
            "toolResult",
            "text",
            "usage",
            "turnEnd"
        ]
    );
    assert_eq!(out[0].0, 2_000, "the line's microseconds, in milliseconds");
    let WbEvent::Thinking { text, .. } = &out[2].1 else {
        panic!("thinking")
    };
    assert_eq!(text, "The user wants a folder.", "chunks join into one event");
    let WbEvent::Tool { name, input, .. } = &out[3].1 else {
        panic!("tool")
    };
    assert_eq!(
        (name.as_str(), &input["command"]),
        ("run_terminal_command", &json!("mkdir -p x && echo made"))
    );
    let WbEvent::ToolResult { output, is_error, .. } = &out[4].1 else {
        panic!("result")
    };
    assert_eq!((output.as_str(), *is_error), ("made\n", false));
    let WbEvent::Usage {
        model,
        input_tokens,
        cache_read_tokens,
        cost_usd,
        ..
    } = &out[6].1
    else {
        panic!("usage")
    };
    assert_eq!(
        (model.as_str(), *input_tokens, *cache_read_tokens),
        ("grok-4.7", 29914, 29696)
    );
    assert!((cost_usd - 0.075252).abs() < 1e-9, "{cost_usd}");
    let WbEvent::TurnEnd {
        status,
        cost_usd,
        cursor,
        duration_ms,
        ..
    } = &out[7].1
    else {
        panic!("end")
    };
    assert_eq!(
        (*status, cursor.as_deref(), *duration_ms),
        (TurnStatus::Completed, Some("p1"), 4_000)
    );
    assert!((cost_usd.unwrap_or_default() - 0.075252).abs() < 1e-9);
}

#[test]
fn a_failed_command_and_a_stopped_turn_read_as_such() {
    let (_, out) = read(&[
        chunk(1_000_000, "user_message_chunk", "Run it"),
        line(
            2_000_000,
            json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "call-1", "status": "completed",
                "rawOutput": { "output_for_prompt": "exit: 2\nno such file\n", "exit_code": 2 },
            }),
        ),
        completed(3_000_000, "cancelled"),
    ]);
    let WbEvent::ToolResult { output, is_error, .. } = &out[2].1 else {
        panic!("result")
    };
    assert_eq!((output.as_str(), *is_error), ("exit: 2\nno such file\n", true));
    let WbEvent::TurnEnd { status, .. } = &out.last().expect("end").1 else {
        panic!("end")
    };
    assert_eq!(*status, TurnStatus::Interrupted);
}

#[test]
fn a_turn_stopped_without_an_end_ends_at_the_next_prompt_or_at_exit() {
    let (mut grok, mut out) = read(&[
        chunk(1_000_000, "user_message_chunk", "First"),
        chunk(1_500_000, "agent_message_chunk", "Work"),
    ]);
    // Settled between reads: the answer so far is on the phone already.
    assert_eq!(kinds(&out), ["user", "turnStart", "text"]);
    grok.line(&chunk(2_000_000, "user_message_chunk", "Second"), 0, &mut out);
    let WbEvent::TurnEnd { status, .. } = &out[3].1 else {
        panic!("end")
    };
    assert_eq!(*status, TurnStatus::Interrupted);
    assert_eq!(kinds(&out)[4..], ["user", "turnStart"]);
    grok.finish(9_000, TurnStatus::Error, &mut out);
    let WbEvent::TurnEnd { status, .. } = &out.last().expect("end").1 else {
        panic!("end")
    };
    assert_eq!(*status, TurnStatus::Error);
}
