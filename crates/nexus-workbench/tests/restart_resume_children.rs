//! A restart that cuts a child's turn while its parent waits for it: the parent must hear that the child was cut.
use crate::support::*;
use nexus_workbench::Limits;
use nexus_workbench::event::SessionAgent;

/// A6: background work outlives its turn, so the session is idle, not cut. A restart kills the work, and the session
/// must be told: its log still shows the work running, and nothing runs it again.
#[tokio::test]
async fn a_session_is_told_when_a_restart_killed_its_background_work() {
    use nexus_workbench::event::{TaskStatus, WbEvent};
    let s = setup("resume-background", Limits::default());
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_CLAUDE_BACKGROUND_MS".into(), "60000".into());
    let id = root(&s, new_root(&s.project, "run it in the background")).await.id;
    let events = wait_for(&s.workbench, &id, |events| turn_ends(events).len() == 1).await;
    // The control: the turn ended, and the work did not.
    assert!(
        events.iter().any(|e| matches!(
            &e.event,
            WbEvent::Task {
                status: TaskStatus::Running,
                ..
            }
        )),
        "the stand-in started no background work: {events:#?}"
    );
    s.workbench.shutdown().await;
    let after = reopen(&s, Limits::default());
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let events = after.events(&id, 0).expect("events");
    // Only what came after the turn the work outlived: the prompt itself names the background.
    let ended = events
        .iter()
        .rev()
        .find(|e| matches!(e.event, WbEvent::TurnEnd { .. }))
        .map_or(0, |e| e.seq);
    let told = events.iter().filter(|e| e.seq > ended).any(|e| match &e.event {
        WbEvent::Notice { text } | WbEvent::User { text, .. } => text.to_lowercase().contains("background"),
        _ => false,
    });
    assert!(told, "the session was not told its background work died: {events:#?}");
    after.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A5: `resume_cut_turns` skips sessions with a parent, so a cut child stays interrupted. Its parent must have the
/// child's result after the restart (`list_sessions`), or it waits for a session that will never answer.
#[tokio::test]
async fn a_parent_hears_that_a_restart_cut_its_child() {
    let s = setup("resume-cut-child", Limits::default());
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_CLAUDE_SLOW_MS".into(), "30000".into());
    let lead = root_at_work(&s, new_root(&s.project, "relay")).await;
    let child = start(&s, &lead.id, SessionAgent::Claude, "Worker", "slow work").await;
    wait_for(&s.workbench, &child.id, |events| !events.is_empty()).await;
    s.workbench.shutdown().await;
    let after = reopen(&s, Limits::default());
    assert!(
        has_result(&after, &lead.id, &child.id),
        "the parent has no result for the child the restart cut: {:#?}",
        after.events(&child.id, 0)
    );
    after.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
