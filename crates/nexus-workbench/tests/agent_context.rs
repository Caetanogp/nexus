//! The person's agent context at a session's start ([`nexus_workbench::Host::agent_context`]): the workbench asks the
//! host for it before each launch, for the agent that starts, and a notice the host answers lands in the transcript
//! before the agent's turn ends. A host with nothing to say adds nothing.
use crate::support;

use nexus_workbench::event::{SessionAgent, StoredEvent, WbEvent};
use nexus_workbench::{Limits, NewThread};
use support::*;

const NOTICE: &str = "Nexus could not be reached, so this session uses your instructions and skills as of 2026-12-11.";

fn notices(events: &[StoredEvent]) -> Vec<(usize, String)> {
    events
        .iter()
        .enumerate()
        .filter_map(|(at, e)| match &e.event {
            WbEvent::Notice { text, .. } => Some((at, text.clone())),
            _ => None,
        })
        .collect()
}

fn calls(s: &Setup) -> Vec<SessionAgent> {
    s.host
        .agent_context_calls
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

async fn first_turn(s: &Setup, new: NewThread) -> Vec<StoredEvent> {
    let created = s.workbench.create_thread(new).await.unwrap_or_else(|e| panic!("{e}"));
    wait_for(&s.workbench, &created.id, |e| turn_ends(e).len() == 1).await
}

#[tokio::test]
async fn the_hosts_notice_reaches_the_transcript_before_the_turn_ends() {
    let s = setup("agent-context-notice", Limits::default());
    *s.host.agent_context_notice.lock().unwrap_or_else(|p| p.into_inner()) = Some(NOTICE.into());
    let events = first_turn(&s, new_root(&s.project, "hello")).await;
    let found = notices(&events);
    let (at, _) = found
        .iter()
        .find(|(_, text)| text == NOTICE)
        .unwrap_or_else(|| panic!("no agent context notice: {events:#?}"));
    let end = events
        .iter()
        .position(|e| matches!(e.event, WbEvent::TurnEnd { .. }))
        .expect("a turn end");
    assert!(*at < end, "the notice comes before the turn ends");
    assert_eq!(calls(&s), vec![SessionAgent::Claude]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}

#[tokio::test]
async fn a_host_with_nothing_to_say_adds_nothing_and_codex_is_asked_for_codex() {
    let s = setup("agent-context-quiet", Limits::default());
    let events = first_turn(
        &s,
        NewThread {
            agent: SessionAgent::Codex,
            ..new_root(&s.project, "hello")
        },
    )
    .await;
    assert!(!notices(&events).iter().any(|(_, text)| text == NOTICE), "{events:#?}");
    assert_eq!(calls(&s), vec![SessionAgent::Codex]);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(s.root);
}
