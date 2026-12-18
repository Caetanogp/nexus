use super::*;
use nexus_workbench::event::{SessionAgent, TurnStatus};
use serde_json::json;

fn session(name: Option<&str>, title: &str, model: Option<&str>) -> ThreadSummary {
    serde_json::from_value(json!({
        "id": "t1", "projectId": "p1", "title": title, "name": name, "agent": "claude", "model": model,
        "permissionMode": "default", "via": "nexus", "status": "idle", "costUsd": 0.0, "nexusSessions": [],
        "contextTokens": null, "contextWindow": null, "createdAt": 1, "updatedAt": 1, "archived": false
    }))
    .expect("a summary")
}

fn approval(tool: &str, input: Value) -> WbEvent {
    WbEvent::Approval {
        request_id: "r".into(),
        tool_use_id: None,
        tool: tool.into(),
        input,
        description: None,
        suggestions: vec![],
        parent: None,
    }
}

fn end(status: TurnStatus, duration_ms: u64, error: Option<&str>) -> WbEvent {
    WbEvent::TurnEnd {
        turn_id: "t".into(),
        status,
        cost_usd: None,
        duration_ms,
        error: error.map(String::from),
        cursor: None,
    }
}

#[test]
fn the_title_names_the_session_its_project_and_its_computer() {
    let named = session(Some("fix-auth-flaky"), "Fix the flaky auth tests", None);
    assert_eq!(
        title(Some(&named), "", Some("nexus"), None),
        "fix-auth-flaky \u{b7} nexus"
    );
    assert_eq!(
        title(Some(&named), "", Some("nexus"), Some("build-box")),
        "fix-auth-flaky \u{b7} nexus on build-box"
    );
    // No name: the title. No title either: the caller's, then "Untitled session".
    let titled = session(None, "Fix the flaky auth tests", None);
    assert_eq!(title(Some(&titled), "", None, None), "Fix the flaky auth tests");
    let blank = session(Some("  "), " ", None);
    assert_eq!(title(Some(&blank), "Caller's title", None, None), "Caller's title");
    assert_eq!(
        title(Some(&blank), "", None, Some("box")),
        "Untitled session \u{b7} on box"
    );
    assert_eq!(title(None, "", None, None), UNTITLED);
    // A long name is cut, so the project still shows.
    let long = session(Some(&"x".repeat(100)), "", None);
    assert!(title(Some(&long), "", Some("p"), None).ends_with("\u{2026} \u{b7} p"));
}

#[test]
fn the_context_names_the_agent_and_the_model() {
    let label = harness(SessionAgent::Claude).label();
    assert_eq!(
        context(&session(None, "t", Some("claude-opus-5-5"))),
        format!("{label} \u{b7} Opus 5.5")
    );
    assert_eq!(context(&session(None, "t", None)), label);
    assert_eq!(body("Finished", Some("Codex")), "Finished\nCodex");
    assert_eq!(body("Finished", Some("")), "Finished");
}

#[test]
fn an_approval_says_what_it_asks_for() {
    let said = |tool: &str, input: Value| message(&approval(tool, input), None).unwrap_or_default();
    assert_eq!(
        said("Bash", json!({ "command": "cargo test -p nexus-auth\necho done" })),
        "Wants to run: cargo test -p nexus-auth"
    );
    assert_eq!(
        said("Edit", json!({ "file_path": "src/notify.rs" })),
        "Wants to edit: src/notify.rs"
    );
    assert_eq!(said("Write", json!({ "file_path": "a.md" })), "Wants to write: a.md");
    let deep = format!("/{}/notify.rs", "d".repeat(100));
    let edit = said("Edit", json!({ "file_path": deep }));
    assert!(
        edit.starts_with("Wants to edit: \u{2026}") && edit.ends_with("/notify.rs"),
        "{edit}"
    );
    assert_eq!(
        said("WebFetch", json!({ "url": "https://example.com" })),
        "Wants to fetch: https://example.com"
    );
    assert_eq!(
        said("mcp__linear__save_issue", json!({})),
        "Wants to use save_issue (linear)"
    );
    assert_eq!(
        said("ExitPlanMode", json!({ "plan": "x" })),
        "Has a plan for you to approve"
    );
    assert_eq!(said("Frobnicate", json!({})), "Needs your approval for Frobnicate");
    assert_eq!(said("Bash", json!({})), "Needs your approval for Bash");
    let mut described = approval("Frobnicate", json!({}));
    if let WbEvent::Approval { description, .. } = &mut described {
        *description = Some("Reset the cache".into());
    }
    assert_eq!(
        message(&described, None).as_deref(),
        Some("Needs your approval: Reset the cache")
    );
}

#[test]
fn a_question_quotes_itself() {
    let asks = |input: Value| message(&approval("AskUserQuestion", input), None).unwrap_or_default();
    let one = json!({ "questions": [{ "question": "Which base branch?" }] });
    assert_eq!(asks(one), "Asks: Which base branch?");
    let two = json!({ "questions": [{ "question": "Which base?" }, { "question": "Squash?" }] });
    assert_eq!(asks(two), "Asks: Which base? (and 1 more)");
    assert_eq!(asks(json!({})), "Has a question for you");
}

#[test]
fn a_sub_agents_approval_names_it() {
    let asks = approval("Bash", json!({ "command": "rg -n token src/" }));
    assert_eq!(
        message(&asks, Some("Read the auth tests")).as_deref(),
        Some("The sub-agent \u{201c}Read the auth tests\u{201d} wants to run: rg -n token src/")
    );
    let question = approval("AskUserQuestion", json!({}));
    assert_eq!(
        message(&question, Some("Map the callers")).as_deref(),
        Some("The sub-agent \u{201c}Map the callers\u{201d} has a question for you")
    );
}

#[test]
fn a_turns_end_says_how_long_it_took_or_why_it_stopped() {
    let said = |event: WbEvent| message(&event, None);
    assert_eq!(
        said(end(TurnStatus::Completed, 252_000, None)).as_deref(),
        Some("Finished after 4 min 12 s")
    );
    assert_eq!(
        said(end(TurnStatus::Completed, 38_400, None)).as_deref(),
        Some("Finished after 38 s")
    );
    assert_eq!(
        said(end(TurnStatus::Completed, 120_000, None)).as_deref(),
        Some("Finished after 2 min")
    );
    assert_eq!(
        said(end(TurnStatus::Completed, 3_780_000, None)).as_deref(),
        Some("Finished after 1 h 3 min")
    );
    assert_eq!(said(end(TurnStatus::Completed, 400, None)).as_deref(), Some("Finished"));
    assert_eq!(
        said(end(TurnStatus::Error, 1, Some("rate limit reached (429)\nretry later"))).as_deref(),
        Some("Stopped: rate limit reached (429)")
    );
    assert_eq!(
        said(end(TurnStatus::Error, 1, None)).as_deref(),
        Some("Stopped with an error")
    );
    // The person stopped it themselves.
    assert_eq!(said(end(TurnStatus::Interrupted, 1, None)), None);
    assert_eq!(said(WbEvent::notice("x")), None);
}
