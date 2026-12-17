use serde_json::json;

use super::*;

#[test]
fn claude_faults_that_pass_are_told_from_ones_that_do_not() {
    // The status Claude Code reports decides first.
    assert_eq!(Busy::of_claude(Some(529), ""), Some(Busy::Overloaded));
    assert_eq!(Busy::of_claude(Some(429), ""), Some(Busy::RateLimited));
    assert_eq!(Busy::of_claude(Some(502), ""), Some(Busy::ServerError));
    assert_eq!(Busy::of_claude(Some(401), "API Error: 529"), None);
    // Without one, the words of the error.
    let raw = r#"API Error: 529 {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
    assert_eq!(Busy::of_claude(None, raw), Some(Busy::Overloaded));
    assert_eq!(
        Busy::of_claude(None, "API Error: Connection error."),
        Some(Busy::Connection)
    );
    assert_eq!(Busy::of_claude(None, "API Error: 402 budget exceeded"), None);
    assert_eq!(Busy::of_claude(None, "Prompt is too long"), None);
}

#[test]
fn codex_faults_that_pass_are_told_from_ones_that_do_not() {
    assert_eq!(Busy::of_codex(Some(&json!("serverOverloaded"))), Some(Busy::Overloaded));
    assert_eq!(
        Busy::of_codex(Some(&json!({"responseStreamDisconnected": {}}))),
        Some(Busy::Connection)
    );
    // A status the server sent decides: a sign-in failure is no passing fault.
    assert_eq!(
        Busy::of_codex(Some(&json!({"httpConnectionFailed": {"httpStatusCode": 401}}))),
        None
    );
    assert_eq!(
        Busy::of_codex(Some(&json!({"httpConnectionFailed": {"httpStatusCode": 503}}))),
        Some(Busy::ServerError)
    );
    assert_eq!(Busy::of_codex(Some(&json!("usageLimitExceeded"))), None);
    assert_eq!(Busy::of_codex(None), None);
}

#[test]
fn a_busy_turn_runs_again_three_times_then_says_so_plainly() {
    let said = Busy::Overloaded.sentence("Claude");
    let waits: Vec<_> = (0..4).map(|tries| next(&said, tries).0).collect();
    assert_eq!(waits, [Some(WAITS[0]), Some(WAITS[1]), Some(WAITS[2]), None]);
    // About two minutes in all.
    let total: Duration = WAITS.iter().sum();
    assert!((Duration::from_secs(90)..=Duration::from_secs(150)).contains(&total));
    assert_eq!(next(&said, 0).1, "Claude's servers are overloaded. Retrying in 10 s.");
    assert_eq!(
        next(&said, 3).1,
        "Claude's servers are overloaded. Nexus tried 3 more times. Send a message to try again."
    );
}
