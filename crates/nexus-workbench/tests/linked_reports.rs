use crate::support;

#[path = "linked_reports/restart.rs"]
mod restart;

use std::sync::atomic::Ordering;
use std::time::Duration;

use nexus_workbench::event::{Sender, SessionAgent, TurnStatus, WbEvent};
use nexus_workbench::linked::{Link, SPAWNED_BY_CREW, results::RESULTS_HEADER};
use nexus_workbench::{Limits, NewThread, NewWorktree, OrchCode, Wait};
use support::*;

fn batches(workbench: &nexus_workbench::Workbench, id: &str) -> Vec<String> {
    users(&workbench.events(id, 0).expect("events"))
        .into_iter()
        .map(|(text, _)| text)
        .filter(|text| text.starts_with(RESULTS_HEADER))
        .collect()
}

async fn no_pending(s: &Setup, parent: &str, child: &str) {
    until("parent read the result", || !has_result(&s.workbench, parent, child)).await;
    assert_eq!(thread(&s.workbench, parent).pending_results, 0);
}

fn reaper_setup(name: &str) -> Setup {
    setup_with(name, bounded(), true, |mut config| {
        config.idle_after = Duration::ZERO;
        config
    })
}

fn assert_resumed_with_result(s: &Setup, parent: &str, child: &str, text: &str) {
    let events = s.workbench.events(parent, 0).expect("events");
    assert_eq!(turn_ends(&events), vec![TurnStatus::Completed; 3]);
    assert!(
        events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Session { resumed: true, .. }))
    );
    let messages = users(&events);
    assert_eq!(messages.len(), 3);
    let (batch, sender) = &messages[2];
    assert!(batch.starts_with(RESULTS_HEADER));
    assert!(batch.contains(text), "{batch}");
    assert!(matches!(sender, Some(Sender::Session { thread_id, .. }) if thread_id == child));
}

#[tokio::test]
async fn a_reaped_parent_resumes_for_a_report() {
    let s = reaper_setup("reaped-parent-report");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead.id).await;
    s.workbench
        .report_to_parent(&c.id, "The build is blocked")
        .expect("report");

    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 3).await;
    assert_resumed_with_result(&s, &lead.id, &c.id, "report=\"true\">The build is blocked");
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_report_during_the_idle_shutdown_resumes_the_parent_without_a_sweep() {
    let s = reaper_setup("report-during-idle-shutdown");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench.reap_idle();
    s.workbench.report_to_parent(&c.id, "Plan changed").expect("report");
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 3).await;
    assert_resumed_with_result(&s, &lead.id, &c.id, "Plan changed");
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn an_unread_report_resumes_the_parent_after_reopen() {
    let s = reaper_setup("unread-report-after-reopen");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let before = wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    let prior_seq = before.last().expect("prior events").seq;
    no_pending(&s, &lead.id, &c.id).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead.id).await;

    s.host
        .extra
        .lock()
        .expect("fake environment")
        .insert("FAKE_CLAUDE_INIT_ONLY".into(), "1".into());
    s.workbench
        .report_to_parent(&c.id, "The build is blocked")
        .expect("report");
    wait_for(&s.workbench, &lead.id, |events| {
        events.iter().any(|row| {
            row.seq > prior_seq
                && matches!(&row.event, WbEvent::Connection { connection } if connection.native_id.is_some())
        })
    })
    .await;
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    s.workbench.shutdown().await;
    s.host
        .extra
        .lock()
        .expect("fake environment")
        .remove("FAKE_CLAUDE_INIT_ONLY");

    let reopened = reopen(&s, bounded());
    assert!(has_result(&reopened, &lead.id, &c.id));
    reopened.reap_idle();
    let events = wait_for(&reopened, &lead.id, |e| turn_ends(e).len() == 4).await;
    assert_eq!(
        turn_ends(&events),
        [
            TurnStatus::Completed,
            TurnStatus::Completed,
            TurnStatus::Interrupted,
            TurnStatus::Completed
        ]
    );
    let messages = users(&events);
    assert_eq!(messages.len(), 4);
    assert!(messages[3].0.contains("The build is blocked"));
    assert!(matches!(&messages[3].1, Some(Sender::Session { thread_id, .. }) if thread_id == &c.id));
    until("reopened parent reads the report", || {
        !has_result(&reopened, &lead.id, &c.id)
    })
    .await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_reaped_parent_resumes_for_an_owed_turn() {
    let s = reaper_setup("reaped-parent-turn");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;
    s.workbench
        .message_session(&lead.id, &c.id, "relay Check again")
        .await
        .expect("parent asks");
    wait_for(&s.workbench, &c.id, |e| {
        e.iter()
            .filter(|row| matches!(row.event, WbEvent::TurnStart { .. }))
            .count()
            == 2
    })
    .await;

    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead.id).await;
    assert!(s.workbench.is_live(&c.id));
    end_relay(&s, &c.id).await;
    let child_events = s.workbench.events(&c.id, 0).expect("child events");
    let owed = turn_end_seqs(&child_events)[1];

    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 3).await;
    assert_resumed_with_result(&s, &lead.id, &c.id, &format!("seq=\"{owed}\""));
    assert!(!batches(&s.workbench, &lead.id)[1].contains("report=\"true\""));
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_stopped_parent_reads_its_report_on_the_next_person_message() {
    let s = reaper_setup("stopped-parent-report");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench.stop(&lead.id).expect("person stops parent");
    until_stopped(&s.workbench, &lead.id).await;
    s.workbench
        .report_to_parent(&c.id, "The build is blocked")
        .expect("report");
    s.workbench.reap_idle();
    assert!(!s.workbench.is_live(&lead.id));
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    assert_eq!(batches(&s.workbench, &lead.id).len(), 1);

    s.workbench
        .send(&lead.id, "What happened?")
        .await
        .expect("person resumes");
    let events = answered(&s.workbench, &lead.id, "What happened?").await;
    assert_eq!(turn_ends(&events), vec![TurnStatus::Completed; 3]);
    let messages = users(&events);
    assert_eq!(messages.len(), 4);
    assert!(messages[2].0.contains("report=\"true\">The build is blocked"));
    assert!(matches!(&messages[2].1, Some(Sender::Session { thread_id, .. }) if thread_id == &c.id));
    assert_eq!(messages[3], ("What happened?".into(), None));
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn interrupting_a_reaped_parent_leaves_the_report_for_the_person() {
    let s = reaper_setup("interrupted-reaped-parent");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead.id).await;
    s.workbench.interrupt(&lead.id).expect("interrupt parent");

    s.workbench
        .report_to_parent(&c.id, "The build is blocked")
        .expect("report");
    s.workbench.reap_idle();
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    s.workbench
        .send(&lead.id, "What happened?")
        .await
        .expect("person resumes");
    let events = answered(&s.workbench, &lead.id, "What happened?").await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed; 3]);
    assert_eq!(users(&events).len(), 4);
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_reaped_parent_in_a_paused_tree_waits_for_the_person() {
    let limits = Limits {
        max_auto_turns: Some(1),
        ..bounded()
    };
    let s = setup_with("reaped-paused-parent", limits, true, |mut config| {
        config.idle_after = Duration::ZERO;
        config
    });
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;
    assert!(thread(&s.workbench, &lead.id).crew_paused);
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead.id).await;

    s.workbench
        .report_to_parent(&c.id, "The build is blocked")
        .expect("report");
    s.workbench.reap_idle();
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    s.workbench
        .send(&lead.id, "What happened?")
        .await
        .expect("person resumes");
    let events = answered(&s.workbench, &lead.id, "What happened?").await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed; 3]);
    assert_eq!(users(&events).len(), 4);
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_failed_resume_leaves_the_report_for_the_person() {
    let limits = Limits {
        max_auto_turns: Some(2),
        ..bounded()
    };
    let s = setup_with("reaped-parent-retry", limits, true, |mut config| {
        config.idle_after = Duration::ZERO;
        config
    });
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead.id).await;

    s.host.refuse_next_launch.store(true, Ordering::SeqCst);
    s.workbench
        .report_to_parent(&c.id, "The build is blocked")
        .expect("report");
    wait_for(&s.workbench, &lead.id, |e| {
        e.iter().any(|row| matches!(row.event, WbEvent::QueueCancel { .. }))
    })
    .await;
    assert!(!s.workbench.is_live(&lead.id));
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    assert_eq!(
        s.workbench.list_children(&lead.id).expect("list").limits.turns_left,
        Some(1)
    );

    s.workbench.reap_idle();
    s.workbench.reap_idle();
    let retried = until("unexpected automatic retry", || {
        s.host
            .launches
            .lock()
            .expect("launches")
            .iter()
            .filter(|launch| launch.thread_id == lead.id)
            .count()
            > 2
    });
    assert!(tokio::time::timeout(Duration::from_millis(250), retried).await.is_err());
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    s.workbench
        .send(&lead.id, "What happened?")
        .await
        .expect("person resumes");
    let events = answered(&s.workbench, &lead.id, "What happened?").await;
    assert_eq!(
        turn_ends(&events),
        [
            TurnStatus::Completed,
            TurnStatus::Completed,
            TurnStatus::Error,
            TurnStatus::Completed
        ]
    );
    let cancelled = events
        .iter()
        .find_map(|row| match row.event {
            WbEvent::QueueCancel { seq } => Some(seq),
            _ => None,
        })
        .expect("failed batch was cancelled");
    assert!(
        !events
            .iter()
            .any(|row| matches!(row.event, WbEvent::Read { seq } if seq == cancelled))
    );
    assert_eq!(users(&events).iter().filter(|(_, sender)| sender.is_none()).count(), 2);
    assert_eq!(
        s.host
            .launches
            .lock()
            .expect("launches")
            .iter()
            .filter(|launch| launch.thread_id == lead.id)
            .count(),
        3
    );
    assert!(
        batches(&s.workbench, &lead.id)
            .last()
            .expect("report batch")
            .contains("The build is blocked")
    );
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn stop_session_revokes_a_reaped_parents_automatic_resume() {
    let limits = Limits {
        max_depth: Some(2),
        ..bounded()
    };
    let s = setup_with("reaped-parent-stop-session", limits, true, |mut config| {
        config.idle_after = Duration::ZERO;
        config
    });
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let parent = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let leaf = finished_child(&s, &parent.id, child(SessionAgent::Claude, "Check the tests")).await;
    wait_for(&s.workbench, &parent.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &parent.id, &leaf.id).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &parent.id).await;

    assert!(!s.workbench.stop_child(&lead.id, &parent.id).expect("stop_session"));
    assert_eq!(s.workbench.halt(&parent.id).expect("halt"), None);
    s.workbench
        .report_to_parent(&leaf.id, "The tests failed")
        .expect("report");
    s.workbench.reap_idle();
    assert!(!s.workbench.is_live(&parent.id));
    assert!(has_result(&s.workbench, &parent.id, &leaf.id));

    s.workbench
        .send(&parent.id, "What happened?")
        .await
        .expect("person resumes");
    let events = answered(&s.workbench, &parent.id, "What happened?").await;
    assert_eq!(turn_ends(&events), [TurnStatus::Completed; 3]);
    assert_eq!(users(&events).len(), 4);
    no_pending(&s, &parent.id, &leaf.id).await;
    assert_eq!(batches(&s.workbench, &parent.id).len(), 2);
    cross::done(s).await;
}

#[tokio::test]
async fn a_persons_turn_stays_in_the_child_until_the_parent_asks_again() {
    let s = setup("private-until-parent-asks", bounded());
    let lead = root(&s, new_root(&s.project, "Coordinate the release")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench
        .send(&c.id, "Talk with me here")
        .await
        .expect("person sends");
    answered(&s.workbench, &c.id, "Talk with me here").await;
    assert!(!has_result(&s.workbench, &lead.id, &c.id));
    assert_eq!(thread(&s.workbench, &lead.id).pending_results, 0);

    s.workbench
        .send(&lead.id, "relay Continue")
        .await
        .expect("lead at work");
    wait_for(&s.workbench, &lead.id, |e| {
        e.iter()
            .filter(|e| matches!(e.event, WbEvent::TurnStart { .. }))
            .count()
            == 3
    })
    .await;
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert!(got.results.is_empty());
    assert_eq!(
        batches(&s.workbench, &lead.id).len(),
        1,
        "no automatic or person-carried private result"
    );

    s.workbench
        .message_session(&lead.id, &c.id, "Check the new build")
        .await
        .expect("parent asks");
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert_eq!(got.results.len(), 1);
    let events = s.workbench.events(&c.id, 0).expect("child events");
    assert_eq!(got.results[0].seq, *turn_end_seqs(&events).last().expect("end"));
    assert_eq!(turn_ends(&events).len(), 3);
    relay(&s, &lead.id, &got.text()).await;
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn the_latest_turn_answers_the_parent_when_the_person_steps_in() {
    let s = setup("person-helps-child", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    s.workbench
        .send(&c.id, "Here is the missing detail")
        .await
        .expect("person sends");
    let events = answered(&s.workbench, &c.id, "Here is the missing detail").await;
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert_eq!(got.results.len(), 1);
    assert_eq!(got.results[0].seq, turn_end_seqs(&events)[1]);
    cross::done(s).await;
}

#[tokio::test]
async fn the_first_crew_turn_is_owed_without_a_sender() {
    let s = setup("crew-first-result", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let c = s
        .workbench
        .create_thread(NewThread {
            parent: Some(Link {
                thread_id: lead.id.clone(),
                spawned_by: SPAWNED_BY_CREW.into(),
                group_id: Some("crew-test".into()),
            }),
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "Check the build")
        })
        .await
        .expect("crew child");
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert_eq!(got.results.len(), 1);
    assert_eq!(got.results[0].session_id, c.id);
    assert_eq!(users(&s.workbench.events(&c.id, 0).expect("events"))[0].1, None);
    cross::done(s).await;
}

#[tokio::test]
async fn an_open_wait_carries_an_owed_turn_and_report_in_order() {
    let s = setup("report-wait", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let running = start(&s, &lead.id, SessionAgent::Claude, "Second", "relay Finish later").await;
    let waiting = nexus_task::spawn({
        let workbench = s.workbench.clone();
        let lead = lead.id.clone();
        async move { workbench.wait_children(&lead, Wait::default()).await.expect("wait") }
    });
    until("wait is open", || {
        thread(&s.workbench, &lead.id).waits_on.contains(&c.id)
    })
    .await;
    s.workbench.report_to_parent(&c.id, "Plan <changed>").expect("report");
    // Stopped once its agent runs: a stop while it is still starting races its start.
    until("the second child runs", || s.workbench.is_live(&running.id)).await;
    s.workbench
        .stop_child(&lead.id, &running.id)
        .expect("stop second child");

    let got = waiting.await.expect("join wait");
    let results: Vec<_> = got.results.iter().filter(|result| result.session_id == c.id).collect();
    assert_eq!(results.len(), 2);
    assert!(!results[0].frame().contains("report="));
    assert_eq!(results[1].last_message, "Plan <changed>");
    assert!(results[1].frame().contains("report=\"true\">Plan &lt;changed&gt;"));
    assert!(batches(&s.workbench, &lead.id).is_empty());
    // Give the stopped child time to settle before relaying to the lead. Both fixtures watch the same relay file.
    until_stopped(&s.workbench, &running.id).await;
    relay(&s, &lead.id, &got.text()).await;
    no_pending(&s, &lead.id, &c.id).await;
    let again = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait again");
    assert!(again.results.iter().all(|result| result.session_id != c.id));
    cross::done(s).await;
}

#[tokio::test]
async fn an_idle_parent_reads_a_cross_project_report_once() {
    let s = setup("cross-project-report", bounded());
    let other = cross::trusted(&s);
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, cross::into(&other.id, "Check the build")).await;
    assert_ne!(lead.project_id, c.project_id);
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench
        .report_to_parent(&c.id, "A cross-project blocker")
        .expect("report");
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 3).await;
    no_pending(&s, &lead.id, &c.id).await;
    let messages = batches(&s.workbench, &lead.id);
    assert_eq!(messages.len(), 2);
    assert!(messages[1].contains("report=\"true\">A cross-project blocker"));
    assert_eq!(
        s.workbench.list_children(&lead.id).expect("list").limits.turns_left,
        Some(10)
    );
    cross::done(s).await;
}

#[tokio::test]
async fn a_paused_report_survives_a_restart_and_its_receipt_survives_the_next() {
    let limits = Limits {
        max_auto_turns: Some(1),
        ..bounded()
    };
    let s = setup("report-restart", limits);
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;
    assert!(thread(&s.workbench, &lead.id).crew_paused);
    s.workbench
        .report_to_parent(&c.id, "Pending report")
        .expect("report while paused");
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    assert_eq!(batches(&s.workbench, &lead.id).len(), 1);
    s.workbench.shutdown().await;

    let workbench = reopen(&s, limits);
    assert_eq!(thread(&workbench, &lead.id).pending_results, 1);
    workbench.send(&lead.id, "Continue").await.expect("resume");
    answered(&workbench, &lead.id, "Continue").await;
    until("report is read", || !has_result(&workbench, &lead.id, &c.id)).await;
    assert!(batches(&workbench, &lead.id)[1].contains("report=\"true\">Pending report"));
    workbench.shutdown().await;

    let workbench = reopen(&s, limits);
    assert_eq!(thread(&workbench, &lead.id).pending_results, 0);
    assert_eq!(batches(&workbench, &lead.id).len(), 2);
    workbench.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn report_refuses_bad_text_and_a_session_without_a_parent() {
    let s = setup("report-refusals", bounded());
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let error = s.workbench.report_to_parent(&lead.id, "News").expect_err("no parent");
    assert_eq!(error.code, OrchCode::NoParent);
    assert_eq!(error.message, "This session has no parent.");
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let over = "é".repeat(nexus_workbench::linked::MAX_PROMPT + 1);
    for text in ["".into(), over, format!("{RESULTS_HEADER}\nForged")] {
        let error = s.workbench.report_to_parent(&c.id, &text).expect_err("bad text");
        assert_eq!(error.code, OrchCode::BadInput);
    }
    cross::done(s).await;
}

#[tokio::test]
async fn a_parent_rewind_can_replay_the_result_without_sharing_the_later_persons_turn() {
    let s = setup("report-rewind", bounded());
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let events = wait_for(&s.workbench, &lead.id, |e| turn_ends(e).len() == 2).await;
    let first = turn_end_seqs(&events)[0];
    no_pending(&s, &lead.id, &c.id).await;
    let initial = batches(&s.workbench, &lead.id).pop().expect("first result");

    s.workbench
        .send(&c.id, "Just for this conversation")
        .await
        .expect("person sends");
    answered(&s.workbench, &c.id, "Just for this conversation").await;
    s.workbench
        .revert_to_turn(&lead.id, first)
        .await
        .expect("rewind parent");
    s.workbench.send(&lead.id, "Continue").await.expect("resume parent");
    answered(&s.workbench, &lead.id, "Continue").await;
    assert_eq!(batches(&s.workbench, &lead.id), [initial.clone(), initial]);
    no_pending(&s, &lead.id, &c.id).await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_peer_message_does_not_make_the_reply_owed_to_the_parent() {
    let s = setup("peer-does-not-owe-parent", bounded());
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let peer = root(&s, new_root(&s.project, "Review")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |events| turn_ends(events).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench
        .message_session(&peer.id, &c.id, "Check the notes")
        .await
        .expect("peer sends");
    answered(&s.workbench, &c.id, "Check the notes").await;
    s.workbench.send(&lead.id, "relay Continue").await.expect("lead waits");
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert!(got.results.is_empty());
    assert_eq!(thread(&s.workbench, &lead.id).pending_results, 0);
    assert_eq!(batches(&s.workbench, &lead.id).len(), 1);
    cross::done(s).await;
}

#[tokio::test]
async fn a_parent_steer_makes_a_persons_running_turn_owed() {
    let s = setup("parent-steers-persons-turn", bounded());
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |events| turn_ends(events).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench
        .send(&c.id, "slow Discuss the build")
        .await
        .expect("person starts turn");
    wait_for(&s.workbench, &c.id, |events| {
        let first_end = turn_end_seqs(events)[0];
        events
            .iter()
            .any(|event| event.seq > first_end && matches!(event.event, WbEvent::Text { .. }))
    })
    .await;
    s.workbench
        .message_session(&lead.id, &c.id, "Tell me the blocker")
        .await
        .expect("parent steers");
    let events = wait_for(&s.workbench, &lead.id, |events| turn_ends(events).len() == 3).await;
    assert_eq!(turn_ends(&s.workbench.events(&c.id, 0).expect("child log")).len(), 2);
    assert!(users(&events).last().expect("result").0.contains("Tell me the blocker"));
    cross::done(s).await;
}

#[tokio::test]
async fn subscribing_to_a_child_delivers_the_next_turn_once() {
    let s = setup("subscribe-to-child", bounded());
    let lead = root(&s, new_root(&s.project, "Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    wait_for(&s.workbench, &lead.id, |events| turn_ends(events).len() == 2).await;
    no_pending(&s, &lead.id, &c.id).await;
    for _ in 0..2 {
        s.workbench.subscribe_session(&lead.id, &c.id).expect("subscribe");
    }
    assert!(
        !has_result(&s.workbench, &lead.id, &c.id),
        "subscribe must not replay an old turn"
    );
    s.workbench.send(&lead.id, "relay Continue").await.expect("lead waits");
    s.workbench.send(&c.id, "First follow-up").await.expect("person sends");
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert_eq!(got.results.len(), 1);
    let child_events = s.workbench.events(&c.id, 0).expect("child log");
    assert_eq!(got.results[0].seq, turn_end_seqs(&child_events)[1]);
    relay(&s, &lead.id, &got.text()).await;
    no_pending(&s, &lead.id, &c.id).await;

    s.workbench.send(&c.id, "Second follow-up").await.expect("person sends");
    answered(&s.workbench, &c.id, "Second follow-up").await;
    let again = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    assert!(again.results.is_empty());
    assert!(!has_result(&s.workbench, &lead.id, &c.id));
    cross::done(s).await;
}

#[tokio::test]
async fn a_report_that_fits_comes_whole_and_has_no_pages() {
    use nexus_workbench::linked::results::MAX_MESSAGE;

    let s = setup("report-boundaries", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let exact_ascii = "x".repeat(MAX_MESSAGE);
    let exact_escaped = format!("{}xy", "\"".repeat(MAX_MESSAGE / 6));
    for exact in [&exact_ascii, &exact_escaped] {
        s.workbench.report_to_parent(&c.id, exact).expect("accept at the limit");
    }
    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    let reports: Vec<_> = got
        .results
        .iter()
        .filter(|result| result.seq < 0)
        .map(|result| {
            assert!(s.workbench.read_session_result(&lead.id, &c.id, result.seq, 0).is_err());
            &result.last_message
        })
        .collect();
    assert_eq!(reports, [&exact_ascii, &exact_escaped]);
    cross::done(s).await;
}

#[tokio::test]
async fn a_long_report_reaches_the_parent_cut_and_reads_whole_in_pages() {
    use nexus_workbench::linked::MAX_PROMPT;
    use nexus_workbench::linked::results::{MAX_MESSAGE, MAX_RESULT_PAGE_BYTES};
    use nexus_workbench::session_results::ResultAvailability;

    let s = setup("report-long", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let c = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    // A pasted log: far over a preview, with text that escapes, and a Tests line only at its end.
    let long = format!("{}\nTests: cargo test passed", "line <a & \"b\">\n".repeat(20_000));
    assert!(long.len() > 8 * MAX_MESSAGE);
    s.workbench
        .report_to_parent(&c.id, &long)
        .expect("a long report is accepted");
    let over = "x".repeat(MAX_PROMPT + 1);
    let error = s.workbench.report_to_parent(&c.id, &over).expect_err("over the cap");
    assert_eq!(error.code, OrchCode::BadInput);
    assert_eq!(error.message, format!("A report has 1 to {MAX_PROMPT} characters."));

    let got = s
        .workbench
        .wait_children(&lead.id, Wait::default())
        .await
        .expect("wait");
    let report = got.results.iter().find(|result| result.seq < 0).expect("the report");
    assert!(
        report.frame().len() < 2 * MAX_MESSAGE,
        "the preview keeps the frame small"
    );
    assert!(
        report.last_message.contains("[Cut here:"),
        "{}",
        &report.last_message[report.last_message.len() - 200..]
    );
    assert!(long.starts_with(report.last_message.split("\n[Cut here:").next().expect("head")));
    assert_eq!(report.tests.as_deref(), Some("Tests: cargo test passed"));
    // The preview fills the frame as a cut turn's does, so Desktop reads it as cut and shows it without the marker.
    assert_eq!(report.availability, ResultAvailability::Truncated);
    let escaped = nexus_workbench::linked::results::escape(&report.last_message).len();
    assert!((MAX_MESSAGE - 5..=MAX_MESSAGE).contains(&escaped), "{escaped}");

    // The parent read the preview, and the whole text stays for it to page through.
    relay(&s, &lead.id, &got.text()).await;
    no_pending(&s, &lead.id, &c.id).await;
    let mut rebuilt = String::new();
    let mut offset = Some(0);
    let mut pages = 0;
    while let Some(at) = offset {
        let page = s
            .workbench
            .read_session_result(&lead.id, &c.id, report.seq, at)
            .expect("a page");
        assert!(!page.text.is_empty() && page.text.len() <= MAX_RESULT_PAGE_BYTES);
        rebuilt.push_str(&page.text);
        offset = page.next_offset;
        pages += 1;
    }
    assert_eq!(rebuilt, long);
    assert!(pages > 1);

    // Only the parent it went to reads it.
    let other = root(&s, new_root(&s.project, "Someone else")).await;
    assert!(
        s.workbench
            .read_session_result(&other.id, &c.id, report.seq, 0)
            .is_err()
    );
    cross::done(s).await;
}

#[tokio::test]
async fn an_open_wait_reports_a_parent_halt_with_a_pending_result() {
    use nexus_workbench::{BlockReason, store::Store};
    use std::time::Duration;

    let s = setup("halted-parent-wait", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let c = start(&s, &lead.id, SessionAgent::Claude, "Builder", "slow Check the build").await;
    wait_for(&s.workbench, &c.id, |events| {
        events.iter().any(|event| matches!(event.event, WbEvent::Text { .. }))
    })
    .await;
    let waiting = nexus_task::spawn({
        let workbench = s.workbench.clone();
        let lead = lead.id.clone();
        async move {
            workbench
                .wait_children(
                    &lead,
                    Wait {
                        timeout: Duration::from_secs(2),
                        ..Wait::default()
                    },
                )
                .await
                .expect("wait")
        }
    });
    until("wait is open", || {
        thread(&s.workbench, &lead.id).waits_on.contains(&c.id)
    })
    .await;
    // Save the halt without cutting the wait to exercise the interval before the interrupt reaches it.
    Store::open(&s.root.join("workbench.sqlite3"))
        .expect("store")
        .set_halt(&lead.id, Some("person"))
        .expect("halt");
    s.workbench
        .report_to_parent(&c.id, "A result is waiting")
        .expect("report");
    let got = waiting.await.expect("wait task");
    assert!(!got.timed_out && !got.superseded);
    assert!(got.results.is_empty());
    assert_eq!(got.blocked.len(), 1);
    assert_eq!(got.blocked[0].session_id, c.id);
    assert_eq!(got.blocked[0].reason, BlockReason::Halted);
    assert!(has_result(&s.workbench, &lead.id, &c.id));
    cross::done(s).await;
}

#[tokio::test]
async fn an_open_wait_skips_a_report_that_will_not_fit_and_takes_a_smaller_one() {
    use nexus_workbench::linked::results::MAX_MESSAGE;
    use rusqlite::{Connection, params};
    use std::time::Duration;

    let s = setup("wait-room", bounded());
    let lead = root_at_work(&s, new_root(&s.project, "relay Coordinate")).await;
    let filler = finished_child(&s, &lead.id, child(SessionAgent::Claude, "Check the build")).await;
    let large = start(&s, &lead.id, SessionAgent::Claude, "First", "slow Review the build").await;
    wait_for(&s.workbench, &large.id, |events| {
        events.iter().any(|event| matches!(event.event, WbEvent::Text { .. }))
    })
    .await;
    let small = start(&s, &lead.id, SessionAgent::Claude, "Second", "slow Review the notes").await;
    for _ in 0..5 {
        s.workbench
            .report_to_parent(&filler.id, &"x".repeat(MAX_MESSAGE))
            .expect("fill the wait");
    }

    let waiting = nexus_task::spawn({
        let workbench = s.workbench.clone();
        let lead = lead.id.clone();
        async move {
            workbench
                .wait_children(
                    &lead,
                    Wait {
                        timeout: Duration::from_secs(4),
                        ..Wait::default()
                    },
                )
                .await
                .expect("wait")
        }
    });
    until("wait is open", || {
        thread(&s.workbench, &lead.id).waits_on.contains(&small.id)
    })
    .await;

    // Make both reports visible together after the open wait has taken the filler.
    let big_report = "y".repeat(MAX_MESSAGE);
    Connection::open(s.root.join("workbench.sqlite3"))
        .expect("database")
        .execute(
            "insert into linked_reports (thread_id, after_seq, text)
             values (?1, 0, ?3), (?1, 0, 'After the large report'), (?2, 0, 'A short report')",
            params![large.id, small.id, big_report],
        )
        .expect("queue both children's reports");

    let got = waiting.await.expect("wait task");
    assert!(!got.timed_out && !got.superseded);
    assert_eq!(got.results.len(), 7, "six filler results and the short report");
    assert_eq!(got.results.last().expect("short report").session_id, small.id);
    assert_eq!(got.results.last().expect("short report").last_message, "A short report");

    relay(&s, &lead.id, &got.text()).await;
    assert!(has_result(&s.workbench, &lead.id, &large.id));
    let next = s
        .workbench
        .wait_children(
            &lead.id,
            Wait {
                session_ids: Some(vec![large.id]),
                ..Wait::default()
            },
        )
        .await
        .expect("next wait");
    assert_eq!(
        next.results
            .iter()
            .map(|result| result.last_message.as_str())
            .collect::<Vec<_>>(),
        [big_report.as_str(), "After the large report"]
    );
    cross::done(s).await;
}
