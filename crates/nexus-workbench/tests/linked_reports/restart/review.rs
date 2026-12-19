use nexus_workbench::linked::{messages::MessageStatus, outbox::MessageEdit};

use super::*;

#[tokio::test]
async fn shutdown_during_an_automatic_launch_keeps_the_report_for_reopen() {
    let s = reaper_setup("quit-during-result-launch");
    let (lead, child) = settled_crew(&s).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead).await;

    let gate = Arc::new(Semaphore::new(0));
    *s.host.launch_gate.lock().expect("launch gate") = Some(gate.clone());
    s.workbench
        .report_to_parent(&child, "Ready for review")
        .expect("report");
    until("the automatic resume reached the launch gate", || {
        launches_of(&s, &lead).len() == 2
    })
    .await;
    tokio::join!(biased;
        s.workbench.shutdown(),
        async {
            gate.add_permits(1);
            wait_for(&s.workbench, &lead, |rows| {
                rows.iter().any(|row| matches!(row.event, WbEvent::QueueCancel { .. }))
            }).await;
        }
    );
    assert!(armed(&s, &lead));
    *s.host.launch_gate.lock().expect("launch gate") = None;

    let reopened = reopen(&s, bounded());
    reopened.reap_idle();
    wait_for_report(&reopened, &lead, &child, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_result_resume_recovers_when_claude_lost_the_saved_conversation() {
    let s = reaper_setup("result-native-resume-recovery");
    let (lead, child) = settled_crew(&s).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead).await;
    let first = launches_of(&s, &lead).pop().expect("parent's first launch");
    let native = first
        .args
        .windows(2)
        .find(|args| args[0] == "--session-id")
        .expect("native id");
    std::fs::remove_file(s.host.memory.join(&native[1])).expect("delete fake native conversation");

    s.workbench
        .report_to_parent(&child, "Ready for review")
        .expect("report");
    let events = wait_for(&s.workbench, &lead, |events| {
        events.iter().any(|row| {
            matches!(&row.event,
            WbEvent::Notice { text, .. } if text == nexus_workbench::resume_recovery::UNRESUMED)
        })
    })
    .await;
    assert!(events.iter().any(|row| matches!(row.event, WbEvent::Rewind { .. })));
    assert!(armed(&s, &lead));
    // The fake sees a tool reference in the recovery context and asks to run its fixture command.
    let events = wait_for(&s.workbench, &lead, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Approval { .. }))
    })
    .await;
    let request = events
        .iter()
        .find_map(|row| match &row.event {
            WbEvent::Approval { request_id, .. } => Some(request_id.as_str()),
            _ => None,
        })
        .expect("fixture approval");
    s.workbench
        .approve(
            &lead,
            request,
            nexus_workbench::event::Decision::Allow,
            None,
            None,
            None,
        )
        .expect("approve fixture command");
    wait_for_report(&s.workbench, &lead, &child, "Ready for review").await;
    assert_eq!(launches_of(&s, &lead).len(), 3);
    cross::done(s).await;
}

#[tokio::test]
async fn releasing_a_held_person_message_rearms_an_interrupted_live_parent() {
    let s = setup("held-queue-rearms", bounded());
    let (lead, child) = settled_crew(&s).await;
    s.workbench
        .send(&lead, "slow Plan another check")
        .await
        .expect("start active turn");
    s.workbench
        .queue(&lead, "Check the docs")
        .await
        .expect("queue a person message");
    let events = s.workbench.events(&lead, 0).expect("events");
    let seq = events
        .iter()
        .find(|row| {
            matches!(&row.event,
        WbEvent::User { text, from: None, .. } if text == "Check the docs")
        })
        .expect("queued User event")
        .seq;
    s.workbench.queue_hold(&lead, seq, true).expect("hold for edit");
    s.workbench.interrupt(&lead).expect("interrupt active turn");
    wait_for(&s.workbench, &lead, |events| turn_ends(events).len() == 3).await;
    assert!(!armed(&s, &lead));
    s.workbench.queue_hold(&lead, seq, false).expect("release edit");
    answered(&s.workbench, &lead, "Check the docs").await;
    assert_eq!(launches_of(&s, &lead).len(), 1);
    assert!(armed(&s, &lead));
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &lead, &child, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn writing_to_an_archived_parent_starts_it_again_and_rearms_it() {
    let s = setup("person-rearms-archived-run", bounded());
    let (lead, child) = settled_crew(&s).await;
    s.workbench
        .update(
            &lead,
            ThreadPatch {
                archived: Some(true),
                ..Default::default()
            },
        )
        .expect("archive");
    // Archived, its agent stops (`rest`).
    until_stopped(&s.workbench, &lead).await;
    assert!(!armed(&s, &lead));
    s.workbench
        .send(&lead, "Continue coordinating")
        .await
        .expect("person message");
    answered(&s.workbench, &lead, "Continue coordinating").await;
    assert_eq!(launches_of(&s, &lead).len(), 2);
    assert!(armed(&s, &lead));
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &lead, &child, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_parent_steer_leaves_the_childs_turn_subject_to_the_spend_cap() {
    let s = setup("steered-child-spend-cap", bounded());
    let (lead, reporter) = settled_crew(&s).await;
    let worker = s
        .workbench
        .start_child(&lead, child(SessionAgent::Claude, "slow nostep hold Build it"))
        .await
        .expect("start worker")
        .id;
    wait_for(&s.workbench, &worker, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Read { .. })) && turn_ends(events).is_empty()
    })
    .await;
    let sent = s
        .workbench
        .message_child(&lead, &worker, "Check the build")
        .await
        .expect("steer child");
    assert_eq!(sent.status, MessageStatus::Steered);

    s.workbench.set_orchestration_limits(Limits {
        crew_spend_usd: Some(0.0),
        ..bounded()
    });
    s.workbench
        .send(&reporter, "Check one more file")
        .await
        .expect("trip spend from second child");
    answered(&s.workbench, &reporter, "Check one more file").await;
    assert!(thread(&s.workbench, &lead).crew_tripped);
    let events = wait_for(&s.workbench, &worker, |events| !turn_ends(events).is_empty()).await;
    assert_eq!(turn_ends(&events)[0], TurnStatus::Interrupted);
    cross::done(s).await;
}

#[tokio::test]
async fn opening_an_old_database_clears_archived_and_halted_resume_flags() {
    let s = setup("legacy-archive", bounded());
    let (archived, child) = settled_crew(&s).await;
    let (halted, _) = settled_crew(&s).await;
    s.workbench.shutdown().await;
    let db = rusqlite::Connection::open(s.root.join("workbench.sqlite3")).expect("legacy database");
    db.execute("update threads set archived = 1 where id = ?1", [&archived])
        .expect("legacy archive");
    db.execute("update threads set halt = 'person' where id = ?1", [&halted])
        .expect("legacy halt");
    drop(db);
    assert!(armed(&s, &archived));
    assert!(armed(&s, &halted));

    let reopened = reopen(&s, bounded());
    assert!(!armed(&s, &halted));
    reopened
        .update(
            &archived,
            ThreadPatch {
                archived: Some(false),
                ..Default::default()
            },
        )
        .expect("unarchive");
    reopened.report_to_parent(&child, "Pending report").expect("report");
    assert_no_sweep_resume(&s, &reopened, &archived, &child).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

async fn subcrew(s: &Setup) -> (String, String, String) {
    let (lead, middle) = settled_crew(s).await;
    let leaf = finished_child(s, &middle, child(SessionAgent::Claude, "Check the build"))
        .await
        .id;
    wait_for(&s.workbench, &middle, |events| turn_ends(events).len() == 2).await;
    no_pending(s, &middle, &leaf).await;
    (lead, middle, leaf)
}

#[tokio::test]
async fn stop_session_keeps_a_sub_parent_stopped_after_reopen() {
    let limits = Limits {
        max_depth: Some(2),
        ..bounded()
    };
    let s = setup("stop-sub-parent-reopen", limits);
    let (lead, middle, leaf) = subcrew(&s).await;
    assert!(armed(&s, &middle));
    s.workbench.stop_child(&lead, &middle).expect("stop_session");
    until_stopped(&s.workbench, &middle).await;
    assert!(thread(&s.workbench, &middle).halt.is_none());
    s.workbench.shutdown().await;

    let reopened = reopen(&s, limits);
    reopened.report_to_parent(&leaf, "Pending report").expect("report");
    assert_no_sweep_resume(&s, &reopened, &middle, &leaf).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn clearing_a_cascade_halt_does_not_arm_a_non_live_sub_parent() {
    let limits = Limits {
        max_depth: Some(2),
        ..bounded()
    };
    let s = setup("lift-cascade-on-stopped-parent", limits);
    let (lead, middle, leaf) = subcrew(&s).await;
    s.workbench.restart(&middle).expect("retire sub-parent process");
    until_stopped(&s.workbench, &middle).await;
    assert!(armed(&s, &middle));
    s.workbench.stop(&lead).expect("cascade halt");
    until_stopped(&s.workbench, &lead).await;
    assert_eq!(thread(&s.workbench, &middle).halt.as_deref(), Some("parent"));

    s.workbench
        .send(&lead, "Continue coordinating")
        .await
        .expect("clear cascade");
    answered(&s.workbench, &lead, "Continue coordinating").await;
    assert!(thread(&s.workbench, &middle).halt.is_none());
    assert_no_sweep_resume_after_report(&s, &middle, &leaf).await;
    cross::done(s).await;
}

async fn assert_no_sweep_resume_after_report(s: &Setup, lead: &str, child: &str) {
    s.workbench.report_to_parent(child, "Pending report").expect("report");
    assert_no_sweep_resume(s, &s.workbench, lead, child).await;
}

#[tokio::test]
async fn a_successful_handoff_arms_only_the_new_parent() {
    let s = setup("handoff-arms-replacement", bounded());
    let (lead, child) = settled_crew(&s).await;
    let next = s
        .workbench
        .hand_off(
            &lead,
            HandOff {
                agent: SessionAgent::Claude,
                prompt: "Keep coordinating".into(),
                title: None,
                model: None,
                effort: None,
            },
        )
        .await
        .expect("handoff");
    wait_for(&s.workbench, &next.id, |events| {
        turn_ends(events) == [TurnStatus::Completed]
    })
    .await;
    assert!(!armed(&s, &lead));
    assert!(armed(&s, &next.id));
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &next.id, &child, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn reaching_the_turn_or_idle_wait_limit_revokes_resume_across_reopen() {
    for (name, limits) in [
        (
            "natural-turn-pause",
            Limits {
                max_auto_turns: Some(1),
                ..bounded()
            },
        ),
        (
            "natural-wait-pause",
            Limits {
                max_idle_waits: Some(1),
                ..bounded()
            },
        ),
    ] {
        let s = setup(name, limits);
        let (lead, child) = settled_crew(&s).await;
        if limits.max_idle_waits == Some(1) {
            assert!(armed(&s, &lead));
            s.workbench
                .send(&lead, "relay Plan the review")
                .await
                .expect("start waiting turn");
            s.workbench
                .wait_children(
                    &lead,
                    Wait {
                        timeout: Duration::from_secs(1),
                        ..Default::default()
                    },
                )
                .await
                .expect("empty wait");
        }
        assert!(thread(&s.workbench, &lead).crew_paused);
        s.workbench.report_to_parent(&child, "Pending report").expect("report");
        s.workbench.shutdown().await;

        let reopened = reopen(&s, limits);
        assert_no_sweep_resume(&s, &reopened, &lead, &child).await;
        reopened.shutdown().await;
        cross::done(s).await;
    }
}

#[tokio::test]
async fn refunding_a_queued_turn_rearms_the_live_parent_when_the_tree_unpauses() {
    let limits = Limits {
        max_auto_turns: Some(2),
        ..bounded()
    };
    let s = setup("refund-unpauses-result-resume", limits);
    let (lead, _) = settled_crew(&s).await;
    s.host
        .extra
        .lock()
        .expect("fixture env")
        .insert("FAKE_NEXUS_ASK".into(), "1".into());
    let worker = s
        .workbench
        .start_child(&lead, child(SessionAgent::Nexus, "tool"))
        .await
        .expect("start worker")
        .id;
    wait_for(&s.workbench, &worker, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Approval { .. }))
    })
    .await;
    let sent = s
        .workbench
        .message_session(&lead, &worker, "Check a second file")
        .await
        .expect("queue automatic turn");
    assert_eq!(sent.status, MessageStatus::Queued);
    assert!(thread(&s.workbench, &lead).crew_paused);
    assert!(!armed(&s, &lead));

    s.workbench
        .edit_message(
            &lead,
            &worker,
            sent.message_id.expect("queued message"),
            MessageEdit::Cancel,
        )
        .expect("refund its turn");
    assert!(!thread(&s.workbench, &lead).crew_paused);
    assert!(armed(&s, &lead));
    cross::done(s).await;
}
