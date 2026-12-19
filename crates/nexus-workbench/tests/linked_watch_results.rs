//! A linked session that ends its turn while a watched command runs is still at work: its parent gets the result of
//! the turn the exit notice starts, not the "it is running" turn before. With no notice to come (the wake-up limit is
//! spent, the agent read the exit, the person stopped the session), the result goes at the turn's end. Each test
//! replays one scenario with the stand-in `claude`: the lead runs a `slow` turn, the child a `relay` turn that ends on
//! the test's word.

use crate::support;

#[path = "linked_watch_results/continuations.rs"]
mod continuations;

use std::path::Path;
use std::time::Duration;

use nexus_workbench::event::{PermissionMode, SessionAgent, ThreadSummary, WbEvent};
use nexus_workbench::{Config, NewThread, ResultStatus, StartChild, Wait, WaitAnswer, WaitMode, WatchNoticeLimit};
use serde_json::json;
use support::watch::*;
use support::*;

/// A workbench with a repository, for the child's worktree, and the shared terminal.
fn linked_setup(name: &str) -> Setup {
    linked_setup_with(name, WatchNoticeLimit::default())
}

fn linked_setup_with(name: &str, limit: WatchNoticeLimit) -> Setup {
    setup_with(name, bounded(), true, |config| Config {
        terminal: true,
        shell: nexus_workbench::process::Shell::sh(),
        watch_notice_limit: limit,
        ..config
    })
}

fn wait(ids: &[&str], timeout: Duration) -> Wait {
    Wait {
        session_ids: Some(ids.iter().map(|id| id.to_string()).collect()),
        timeout,
        mode: WaitMode::All,
    }
}

async fn wait_on(s: &Setup, lead: &str, child: &str, timeout: Duration) -> WaitAnswer {
    s.workbench
        .wait_children(lead, wait(&[child], timeout))
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

/// A Full access lead in a `slow` turn and its Claude child in a `relay` turn.
async fn lead_and_child(s: &Setup) -> (ThreadSummary, ThreadSummary) {
    let lead = root_at_work(
        s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "slow Lead")
        },
    )
    .await;
    let child = start(s, &lead.id, SessionAgent::Claude, "Runner", "relay Build").await;
    wait_for(&s.workbench, &child.id, |events| {
        events.iter().any(|e| matches!(e.event, WbEvent::TurnStart { .. }))
    })
    .await;
    (lead, child)
}

/// As [`lead_and_child`], with the child in `mode`: below Full access, its commands wait for the person.
async fn lead_and_child_in(s: &Setup, mode: PermissionMode) -> (ThreadSummary, ThreadSummary) {
    let lead = root_at_work(
        s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "slow Lead")
        },
    )
    .await;
    let child = s
        .workbench
        .start_child(
            &lead.id,
            StartChild {
                title: Some("Runner".into()),
                permission_mode: Some(mode),
                ..child(SessionAgent::Claude, "relay Build")
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    wait_for(&s.workbench, &child.id, |events| {
        events.iter().any(|e| matches!(e.event, WbEvent::TurnStart { .. }))
    })
    .await;
    (lead, child)
}

/// A watched command the child's mode leaves for the person to approve, and the child's turn ended on it.
async fn staged_watch(s: &Setup) -> (ThreadSummary, ThreadSummary, String) {
    let (lead, child) = lead_and_child_in(s, PermissionMode::AcceptEdits).await;
    let staged = s
        .workbench
        .terminal(
            &child.id,
            "run",
            json!({"command": gated(&gate(s), "exit 0"), "request_id": "w1", "watch": true}),
            false,
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(staged["status"], "awaitingUser", "{staged}");
    let id = staged["id"].as_str().unwrap_or_default().to_string();
    end_relay(s, &child.id).await;
    (lead, child, id)
}

/// The child's turn is over and no result went to the lead: it is at work in the background.
async fn assert_held(s: &Setup, lead: &str, child: &str) {
    assert!(!has_result(&s.workbench, lead, child), "no result is owed yet");
    let answer = wait_on(s, lead, child, Duration::from_secs(1)).await;
    assert!(answer.timed_out && answer.results.is_empty(), "{answer:?}");
    assert!(
        answer.running.iter().any(|r| r.session_id == child && r.background),
        "{answer:?}"
    );
    // The parent can tell a held command from a sub-agent, and decide to stop it.
    let named = |watching: &Option<String>| watching.as_deref().is_some_and(|name| name.starts_with("while "));
    assert!(
        answer
            .running
            .iter()
            .any(|r| r.session_id == child && named(&r.watching)),
        "{answer:?}"
    );
    let listed = s.workbench.list_children(lead).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        listed
            .sessions
            .iter()
            .any(|c| c.session_id == child && named(&c.waiting_on)),
        "{listed:?}"
    );
}

/// How many times the app was shown session `id`'s summary.
fn summaries_of(s: &Setup, id: &str) -> usize {
    let summaries = s.host.summaries.lock().unwrap_or_else(|p| p.into_inner());
    summaries.iter().filter(|summary| summary.id == id).count()
}

fn gate(s: &Setup) -> std::path::PathBuf {
    s.root.join("gate")
}

async fn watched_gate(s: &Setup, child: &str, request: &str, gate: &Path) -> String {
    run_watched(&s.workbench, child, request, &gated(gate, "exit 0")).await
}

/// The sequence this fix is for: the child ends its turn on a watched command, and the notice wakes it.
#[tokio::test]
async fn the_turn_a_watch_notice_starts_delivers_the_result() {
    let s = linked_setup("wake-result");
    let (lead, child) = lead_and_child(&s).await;
    let gate = gate(&s);
    let command = watched_gate(&s, &child.id, "w1", &gate).await;
    end_relay(&s, &child.id).await;
    let first_end = last_end(&s, &child.id);

    assert_held(&s, &lead.id, &child.id).await;

    open(&gate);
    wait_command_ended(&s.workbench, &child.id, &command).await;
    let events = wait_for(&s.workbench, &child.id, |e| turn_ends(e).len() == 2).await;
    assert_eq!(watch_notices(&events).len(), 1);

    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    let second_end = last_end(&s, &child.id);
    assert_ne!(first_end, second_end);
    assert_eq!(answer.results[0].seq, second_end, "the result is the notice's turn");
    // The stand-in answers the notice's turn as the session's second message.
    assert!(
        answer.results[0].last_message.contains("Message 2"),
        "{:?}",
        answer.results[0].last_message
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn the_watch_notice_resumes_a_reaped_parent_with_the_final_result() {
    let s = setup_with("reaped-parent-watch", bounded(), true, |config| Config {
        terminal: true,
        idle_after: Duration::from_millis(100),
        ..config
    });
    let lead = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "Lead")
        },
    )
    .await;
    let child = start(&s, &lead.id, SessionAgent::Claude, "Runner", "relay Build").await;
    let gate = gate(&s);
    let command = watched_gate(&s, &child.id, "w1", &gate).await;

    until("the parent is reaped while the child is in its turn", || {
        s.workbench.reap_idle();
        !s.workbench.is_live(&lead.id)
    })
    .await;
    end_relay(&s, &child.id).await;
    let first_end = last_end(&s, &child.id);
    s.workbench.reap_idle();
    assert!(!has_result(&s.workbench, &lead.id, &child.id));
    assert!(!s.workbench.is_live(&lead.id));
    assert_eq!(users(&s.workbench.events(&lead.id, 0).expect("parent events")).len(), 1);

    open(&gate);
    wait_command_ended(&s.workbench, &child.id, &command).await;
    let events = wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    let final_end = last_end(&s, &child.id);
    assert_ne!(first_end, final_end);
    let messages = users(&events);
    assert_eq!(messages.len(), 2);
    assert!(messages[1].0.contains(&format!("seq=\"{final_end}\"")));
    assert!(messages[1].0.contains("Message 2"));
    cross::done(s).await;
}

/// With the wake-up limit spent, no notice will come, so the turn's end is the result.
#[tokio::test]
async fn a_spent_wake_up_limit_delivers_at_the_turn_end() {
    let s = linked_setup_with(
        "wake-limit",
        WatchNoticeLimit::try_from(Some(1)).unwrap_or_else(|e| panic!("{e}")),
    );
    let (lead, child) = lead_and_child(&s).await;
    // The only notice the session may get goes out now.
    marker(&s.workbench, &child.id, "spend").await;
    watched_gate(&s, &child.id, "w1", &gate(&s)).await;
    end_relay(&s, &child.id).await;

    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    assert_eq!(answer.results[0].seq, last_end(&s, &child.id));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A command the agent read to its end sends no notice, so the turn's end is the result.
#[tokio::test]
async fn a_command_read_to_its_exit_delivers_at_the_turn_end() {
    let s = linked_setup("wake-read");
    let (lead, child) = lead_and_child(&s).await;
    let command = run_watched(&s.workbench, &child.id, "w1", "printf done").await;
    loop {
        let read = s
            .workbench
            .terminal(&child.id, "read", json!({"id": command, "wait_ms": 5000}), false)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        if !read["terminal"]["exitCode"].is_null() {
            break;
        }
    }
    end_relay(&s, &child.id).await;

    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    let events = s.workbench.events(&child.id, 0).unwrap_or_default();
    assert!(
        watch_notices(&events).is_empty(),
        "no notice for a command the agent read"
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The lead stops the waiting child: its result is delivered and nothing hangs, though the command still runs.
#[tokio::test]
async fn stopping_a_child_held_for_a_notice_delivers_its_result() {
    let s = linked_setup("wake-stop");
    let (lead, child) = lead_and_child(&s).await;
    watched_gate(&s, &child.id, "w1", &gate(&s)).await;
    end_relay(&s, &child.id).await;
    assert_held(&s, &lead.id, &child.id).await;

    assert_eq!(s.workbench.stop_child(&lead.id, &child.id).ok(), Some(true));
    until_stopped(&s.workbench, &child.id).await;
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    assert!(answer.running.is_empty(), "{answer:?}");
    open(&gate(&s));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

fn last_end(s: &Setup, id: &str) -> i64 {
    turn_end_seqs(&s.workbench.events(id, 0).unwrap_or_default())
        .pop()
        .unwrap_or_else(|| panic!("{id} ended no turn"))
}

#[tokio::test]
async fn a_handoff_awaiting_the_person_does_not_hold_the_childs_result() {
    let s = linked_setup("wake-handoff");
    let (lead, child) = lead_and_child(&s).await;
    let staged = s
        .workbench
        .terminal(
            &child.id,
            "request_user",
            json!({"command": "exit 0", "request_id": "handoff", "reason": "Run the check"}),
            false,
        )
        .await
        .expect("stage the handoff");
    assert_eq!(staged["status"], "awaitingUser", "{staged}");
    end_relay(&s, &child.id).await;

    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(5)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A command that waits for the person's approval holds the child, by name, until the person answers: a decline
/// sends no notice, so the result goes at once.
#[tokio::test]
async fn declining_a_staged_watched_command_releases_the_child() {
    let s = linked_setup("wake-decline");
    let (lead, child, command) = staged_watch(&s).await;
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(1)).await;
    assert!(answer.timed_out && answer.results.is_empty(), "{answer:?}");
    let held = answer.running.iter().find(|r| r.session_id == child.id);
    let name = held.and_then(|r| r.watching.clone()).unwrap_or_default();
    assert!(name.ends_with("(awaiting approval)"), "{answer:?}");

    // A report sent while the command holds the child says more is to come.
    s.workbench
        .report_to_parent(&child.id, "The tests wait for approval")
        .unwrap_or_else(|e| panic!("{e:?}"));
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    assert_eq!(answer.results[0].status, ResultStatus::Waiting, "{answer:?}");

    let shown_before = summaries_of(&s, &child.id);
    s.workbench
        .terminal(&child.id, "decline", json!({"id": command}), true)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // The answer is shown at once, and not at the reaper's next sweep.
    until("the child is shown again", || {
        summaries_of(&s, &child.id) > shown_before
    })
    .await;
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    // The report again, as no receipt confirmed it, and the turn's result.
    assert_eq!(answer.results.len(), 2, "{answer:?}");
    // No notice comes for a declined command: the child will do nothing more, and its parent is told so.
    let result = answer
        .results
        .iter()
        .find(|result| result.seq > 0)
        .unwrap_or_else(|| panic!("{answer:?}"));
    assert_eq!(result.status, ResultStatus::Stalled, "{answer:?}");
    assert!(
        result.last_message.contains(&format!("({command}) was declined.")),
        "{}",
        result.last_message
    );
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The person's Stop of a staged watched command also ends the wait for its notice.
#[tokio::test]
async fn stopping_a_staged_watched_command_releases_the_child() {
    let s = linked_setup("wake-stop-staged");
    let (lead, child, command) = staged_watch(&s).await;
    let shown_before = summaries_of(&s, &child.id);
    s.workbench
        .terminal(&child.id, "stop", json!({"id": command}), true)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // The answer is shown at once, and not at the reaper's next sweep.
    until("the child is shown again", || {
        summaries_of(&s, &child.id) > shown_before
    })
    .await;
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// The person's Interrupt halts the child, which refuses notices: it is no longer held for one.
#[tokio::test]
async fn interrupting_a_child_held_for_a_notice_releases_it() {
    let s = linked_setup("wake-interrupt");
    let (lead, child) = lead_and_child(&s).await;
    watched_gate(&s, &child.id, "w1", &gate(&s)).await;
    end_relay(&s, &child.id).await;
    assert_held(&s, &lead.id, &child.id).await;

    s.workbench.interrupt(&child.id).unwrap_or_else(|e| panic!("{e}"));
    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert!(!answer.timed_out, "{answer:?}");
    assert!(answer.running.is_empty(), "{answer:?}");
    open(&gate(&s));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// With two watched commands, the notices wake the child twice: the parent gets both turns' answers, oldest first.
#[tokio::test]
async fn two_watched_commands_report_every_held_turn() {
    let s = linked_setup("wake-two");
    let (lead, child) = lead_and_child(&s).await;
    let (first, second) = (s.root.join("gate-1"), s.root.join("gate-2"));
    watched_gate(&s, &child.id, "w1", &first).await;
    watched_gate(&s, &child.id, "w2", &second).await;
    end_relay(&s, &child.id).await;

    open(&first);
    wait_for(&s.workbench, &child.id, |e| turn_ends(e).len() == 2).await;
    assert!(
        !has_result(&s.workbench, &lead.id, &child.id),
        "the second command still holds it"
    );
    open(&second);
    wait_for(&s.workbench, &child.id, |e| turn_ends(e).len() == 3).await;

    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    let message = &answer.results[0].last_message;
    let (one, two) = (message.find("Message 2"), message.find("Message 3"));
    assert!(one.is_some() && two.is_some() && one < two, "{message:?}");
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A command the agent kept running for the person (a server) never holds the child.
#[tokio::test]
async fn a_kept_running_watched_command_does_not_hold_the_child() {
    let s = linked_setup("wake-kept");
    let (lead, child) = lead_and_child(&s).await;
    s.workbench
        .terminal(
            &child.id,
            "run",
            json!({"command": gated(&gate(&s), "exit 0"), "request_id": "w1", "watch": true, "keep_running": true}),
            false,
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    end_relay(&s, &child.id).await;

    let answer = wait_on(&s, &lead.id, &child.id, Duration::from_secs(20)).await;
    assert_eq!(answer.results.len(), 1, "{answer:?}");
    open(&gate(&s));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// With a limit of 10: a subsession never gets the person's message, so its parent's message gives it its wake-ups
/// again. Without it, a child woken ten times sleeps through every later exit. Over the limit, `terminal_run` says the watch is refused,
/// and the parent is not told the child waits for a notice.
#[tokio::test]
async fn a_parent_message_gives_a_child_its_wake_ups_again() {
    let s = setup_with(
        "wake-parent-reset",
        nexus_workbench::Limits {
            max_auto_turns: Some(40),
            ..bounded()
        },
        true,
        |config| Config {
            terminal: true,
            shell: nexus_workbench::process::Shell::sh(),
            watch_notice_limit: WatchNoticeLimit::try_from(Some(10)).unwrap_or_else(|e| panic!("{e}")),
            ..config
        },
    );
    let (lead, child) = lead_and_child(&s).await;
    let wb = &s.workbench;
    end_relay(&s, &child.id).await;
    for n in 1..=10 {
        marker(wb, &child.id, &format!("wake-{n}")).await;
        wait_for(wb, &child.id, |e| turn_ends(e).len() == n + 1).await;
    }

    let gate = gate(&s);
    let refused = wb
        .terminal(
            &child.id,
            "run",
            json!({"command": gated(&gate, "exit 0"), "request_id": "over", "watch": true}),
            false,
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(refused["watch"], "refused", "{refused}");
    let listed = wb.list_children(&lead.id).unwrap_or_else(|e| panic!("{e}"));
    let entry = listed.sessions.iter().find(|c| c.session_id == child.id);
    assert!(
        entry.is_some_and(|c| c.waiting_on.is_none()),
        "no notice will come, so nothing waits for one: {listed:?}"
    );
    // Unwatched, it would be named by the reminder of a turn that ends while it runs.
    open(&gate);
    let over = refused["id"].as_str().unwrap_or_default().to_string();
    wait_command_ended(wb, &child.id, &over).await;

    wb.message_child(&lead.id, &child.id, "Keep going")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    wait_for(wb, &child.id, |e| turn_ends(e).len() == 12).await;
    let notices = marker(wb, &child.id, "after-parent").await;
    assert_eq!(notices.len(), 11, "{notices:?}");
    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// A root session with a watched command running is not marked as holding a background sub-agent: the hold is a
/// linked session's, for its parent's wait.
#[tokio::test]
async fn a_root_with_a_watched_command_shows_no_background_agent() {
    let s = linked_setup("wake-root");
    let root = idle_session(&s).await;
    run_watched(&s.workbench, &root.id, "w1", &gated(&gate(&s), "exit 0")).await;
    let summary = thread(&s.workbench, &root.id);
    assert!(!summary.in_background, "{summary:?}");
    open(&gate(&s));
    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
