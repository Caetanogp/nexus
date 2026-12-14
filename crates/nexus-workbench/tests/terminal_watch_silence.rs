//! A watched command that prints nothing for a while may be hung: its session hears it once, and the notice takes a
//! wake-up slot only when the session's budget has room.
#![cfg(unix)]

mod support;

use std::time::Duration;

use nexus_workbench::event::{StoredEvent, WbEvent};
use support::watch::*;
use support::*;

const SILENT: &str = "has printed nothing for";

fn silence_rows(events: &[StoredEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match &e.event {
            WbEvent::Notice { text } if text.contains(SILENT) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_silent_watched_command_is_named_once() {
    let s = setup_terminal("watch-silence");
    let session = idle_session(&s).await;
    let gate = s.root.join("never");
    let command = run_watched(&s.workbench, &session.id, "quiet", &gated(&gate, "exit 0")).await;
    let loud = run_watched(
        &s.workbench,
        &session.id,
        "loud",
        "while :; do echo tick; sleep 0.02; done",
    )
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;

    s.workbench.sweep_hung_watches(Duration::from_millis(300));
    let events = wait_for(&s.workbench, &session.id, |e| !silence_rows(e).is_empty()).await;
    let rows = silence_rows(&events);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].contains(&command) && rows[0].contains("terminal_stop"),
        "{rows:?}"
    );
    assert!(!rows[0].contains(&loud), "a command that prints is not hung");

    // Named once: a later sweep says nothing more about it.
    tokio::time::sleep(Duration::from_millis(400)).await;
    s.workbench.sweep_hung_watches(Duration::from_millis(300));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let events = s.workbench.events(&session.id, 0).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(silence_rows(&events).len(), 1);

    open(&gate);
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
