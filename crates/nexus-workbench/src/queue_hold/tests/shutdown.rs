use super::*;

fn inbox_carrier(id: i64) -> WbEvent {
    WbEvent::User {
        text: "linked message".into(),
        images: vec![],
        from: Some(crate::event::Sender::Session {
            thread_id: "sender".into(),
            title: "Sender".into(),
        }),
        inbox_ids: vec![id],
    }
}

#[tokio::test]
async fn a_stale_inbox_carrier_cannot_restore_a_message_already_read() {
    use crate::event::InboxStatus;
    use crate::linked::inbox::InboxAdmission;

    let (workbench, _) = fixture();
    workbench
        .change("t", |record| record.summary.orchestration = true)
        .expect("enable inbox reads");
    let id = queue_inbox_message(&workbench);
    let mut admission = InboxAdmission::begin(&workbench, "t").expect("admit original carrier");
    let seq = admission.log(inbox_carrier(id)).expect("log carrier").seq;
    workbench
        .restore_inbox_prompt("t", seq)
        .expect("restore original carrier");
    assert_eq!(
        workbench
            .read_inbox("t", None)
            .expect("read restored message")
            .message_ids,
        [id]
    );

    drop(admission);
    let row = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(row.state, InboxStatus::Delivered);
    assert_eq!(row.delivered_seq, None);
    assert_eq!(
        workbench
            .events("t", 0)
            .expect("events")
            .iter()
            .filter(|stored| stored.event == WbEvent::QueueCancel { seq })
            .count(),
        1
    );
}

#[tokio::test]
async fn shutdown_waits_for_an_inbox_carrier_without_a_registered_run() {
    use crate::linked::inbox::InboxAdmission;
    use crate::turn_error::TurnError;

    let (workbench, live) = fixture();
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let id = queue_inbox_message(&workbench);
    let mut admission = InboxAdmission::begin(&workbench, "t").expect("admit inbox delivery");
    let seq = admission.log(inbox_carrier(id)).expect("log carrier").seq;
    let shutdown = workbench.shutdown();
    tokio::pin!(shutdown);
    assert!(futures::poll!(&mut shutdown).is_pending());
    assert_eq!(
        workbench
            .start(
                workbench.record("t").expect("session"),
                user_input("linked message"),
                seq,
                StartTurn::LINKED,
                0,
                None,
            )
            .await
            .expect_err("shutdown must refuse a new launch"),
        TurnError::Quit
    );
    drop(admission);
    shutdown.await;
    assert!(workbench.live("t").is_none());
    let row = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(row.state, crate::event::InboxStatus::Pending);
    assert_eq!(row.delivered_seq, None);
}

fn fail_resumed_inbox_before_init(workbench: &Workbench, live: &Live, seq: i64) {
    let say = user_input("linked message");
    {
        let mut state = live.state();
        state.initialized = false;
        state.checkpoint = None;
        state.resend = crate::resume_recovery::Resend::keep(
            crate::event::SessionAgent::Claude,
            true,
            Some(say),
            seq,
            StartTurn::INBOX,
        );
    }
    workbench.send_lined_up("t", live).expect("send opening prompt");
    assert!(live.state().unsent.is_empty());
    live.mark_reaped();
}

#[tokio::test]
async fn a_retry_that_cannot_launch_restores_the_inbox_carrier() {
    let (workbench, live, _hold, id, seq) = checkpoint_held_inbox().await;
    fail_resumed_inbox_before_init(&workbench, &live, seq);

    workbench.finish("t", &live, (1, None), Instant::now()).await;

    let row = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(row.state, crate::event::InboxStatus::Pending);
    assert_eq!(row.delivered_seq, None);
    assert!(workbench.events("t", 0).expect("events").into_iter().any(
        |stored| matches!(stored.event, WbEvent::Error { text, .. } if text == "test host refused a fresh launch")
    ));
}

#[tokio::test]
async fn a_turn_log_failure_does_not_restore_a_dispatched_carrier() {
    let temp = tempfile::tempdir().expect("test directory");
    let path = temp.path().join("inbox.sqlite");
    let (workbench, live) = fixture_with(Store::open(&path).expect("store"), Arc::new(Quiet::default()));
    {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
    }
    rusqlite::Connection::open(&path)
        .expect("test connection")
        .execute_batch(
            "CREATE TRIGGER fail_turn_start BEFORE INSERT ON events
             WHEN json_extract(NEW.body, '$.kind') = 'turnStart'
             BEGIN SELECT RAISE(ABORT, 'test turn log failure'); END;",
        )
        .expect("reject the TurnStart write");
    let id = queue_inbox_message(&workbench);

    assert_eq!(workbench.pump_inbox("t").await.expect("pump inbox"), [id]);

    let row = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(row.state, crate::event::InboxStatus::Delivered);
    assert!(row.delivered_seq.is_some());
    assert!(
        live.state()
            .turns
            .front()
            .is_some_and(|turn| turn.phase == crate::TurnPhase::Active)
    );
    assert!(live.state().unsent.is_empty());
    assert!(
        !workbench
            .events("t", 0)
            .expect("events")
            .into_iter()
            .any(|stored| matches!(stored.event, WbEvent::TurnStart { .. }))
    );
}

#[tokio::test]
async fn reaped_cleanup_keeps_newer_settings() {
    use crate::{Change, Effort, ThreadPatch};

    let (workbench, live) = fixture();
    {
        let mut state = live.state();
        state.said = 3;
        state
            .changes
            .insert("model".into(), (1, Change::Model(Some("old".into()))));
        state
            .changes
            .insert("effort".into(), (2, Change::Effort(Some(Effort::Low))));
        state.changes.insert("fast".into(), (3, Change::Fast(true)));
    }
    live.mark_reaped();
    workbench
        .update(
            "t",
            ThreadPatch {
                model: Some(Some("new".into())),
                effort: Some(None),
                fast: Some(false),
                ..Default::default()
            },
        )
        .expect("save settings for the next run");

    workbench.finish("t", &live, (0, None), Instant::now()).await;

    let saved = workbench.record("t").expect("session").summary;
    assert_eq!(
        (saved.model.as_deref(), saved.effort, saved.fast),
        (Some("new"), None, false)
    );
}

#[tokio::test]
async fn launch_failure_counts_only_person_steers_as_unread() {
    let host = Arc::new(Quiet::default());
    let (workbench, live) = fixture_with(Store::in_memory().expect("store"), host.clone());
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let inner = Arc::downgrade(&workbench.inner);
    *host.before_failed_launch.lock().expect("launch hook") = Some(Box::new(move |request| {
        let workbench = Workbench {
            inner: inner.upgrade().expect("workbench"),
        };
        let live = workbench.live(&request.thread_id).expect("registered launch");
        let mut state = live.state();
        state.steering.insert(2, crate::SteerSource::Linked);
        state.steering.insert(3, crate::SteerSource::Person);
    }));
    assert!(
        !workbench
            .start(
                workbench.record("t").expect("session"),
                user_input("linked message"),
                1,
                StartTurn::LINKED,
                0,
                None,
            )
            .await
            .expect("test host rejected launch")
    );

    let notices: Vec<_> = workbench
        .events("t", 0)
        .expect("events")
        .into_iter()
        .filter_map(|stored| match stored.event {
            WbEvent::Notice { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices,
        ["The agent could not start, so it did not read your last message. Send it again to continue."]
    );
}

#[tokio::test]
async fn a_connection_refresh_leaves_the_reaped_runs_observations_intact() {
    let (workbench, live) = fixture();
    let connection = {
        let mut state = live.state();
        state.initialized = true;
        state.spawned = true;
        state.connection.mcp = Some(vec![]);
        state.connection.mcp_unavailable = Some("last observation".into());
        state.connection.clone()
    };
    live.mark_reaped();

    assert!(workbench.connection("t").await.is_err());
    assert_eq!(live.state().connection, connection);
}

#[test]
fn a_reaped_run_does_not_publish_late_connection_observations() {
    let (workbench, live) = fixture();
    live.state().connection.model = Some("late observation".into());
    live.mark_reaped();

    workbench
        .publish_connection("t", &live)
        .expect("ignore the observation");

    assert!(workbench.events("t", 0).expect("events").is_empty());
}

#[tokio::test]
async fn cancelling_an_update_cannot_reopen_admission_after_quit() {
    use crate::linked::inbox::InboxAdmission;

    let (workbench, live) = fixture();
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    workbench.reserve_update_restart().expect("reserve update");

    workbench.shutdown().await;
    workbench.shutdown_for_update().await;
    workbench.cancel_update_restart();

    assert!(InboxAdmission::begin(&workbench, "t").is_err());
    assert!(
        workbench
            .start(
                workbench.record("t").expect("session"),
                user_input("late linked message"),
                1,
                StartTurn::LINKED,
                0,
                None,
            )
            .await
            .is_err()
    );
}

fn hold_call(slot: &Mutex<Option<CallGate>>) -> (tokio::sync::oneshot::Receiver<()>, tokio::sync::oneshot::Sender<()>) {
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let (release, blocked) = tokio::sync::oneshot::channel();
    *slot.lock().expect("call gate") = Some(CallGate {
        entered,
        release: blocked,
    });
    (waiting, release)
}

async fn quit_at_deadline(workbench: &Workbench, id: i64) {
    use std::time::Duration;

    let started = tokio::time::Instant::now();
    let deadline = crate::process::GRACE + crate::process::TERM_GRACE + Duration::from_secs(1);
    tokio::time::timeout(deadline + Duration::from_secs(1), workbench.shutdown())
        .await
        .expect("quit finished despite the blocked host");
    assert!(
        started.elapsed() >= deadline,
        "quit must give the carrier a chance to finish"
    );
    let row = workbench.store().inbox_row(id).expect("read inbox").expect("message");
    assert_eq!(row.state, crate::event::InboxStatus::Pending);
    assert_eq!(row.delivered_seq, None);
}

#[tokio::test(start_paused = true)]
async fn quit_restores_an_inbox_carrier_when_the_host_launch_stalls() {
    let host = Arc::new(Quiet::default());
    let (workbench, live) = fixture_with(Store::in_memory().expect("store"), host.clone());
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let id = queue_inbox_message(&workbench);
    let (entered, release) = hold_call(&host.launch_gate);
    let sending = workbench.clone();
    let launch = tokio::spawn(async move { sending.pump_inbox("t").await });
    entered.await.expect("entered the host launch");

    quit_at_deadline(&workbench, id).await;

    release.send(()).expect("finish the stalled launch");
    assert!(launch.await.expect("launch task").expect("pump stopped").is_empty());
    assert_eq!(
        workbench
            .store()
            .inbox_row(id)
            .expect("read inbox")
            .expect("message")
            .state,
        crate::event::InboxStatus::Pending
    );
}

#[tokio::test(start_paused = true)]
async fn quit_restores_the_inbox_carrier_while_recovery_waits_for_host_cleanup() {
    let host = Arc::new(Quiet::default());
    let (workbench, live) = fixture_with(Store::in_memory().expect("store"), host.clone());
    let (_hold, id, seq) = hold_inbox_at_checkpoint(&workbench, &live).await;
    fail_resumed_inbox_before_init(&workbench, &live, seq);
    live.state().nexus_session = Some("old-nexus-session".into());
    let (entered, release) = hold_call(&host.ended_gate);
    let recovering = workbench.clone();
    let cleanup = tokio::spawn(async move { recovering.finish("t", &live, (1, None), Instant::now()).await });
    entered.await.expect("entered host cleanup");
    assert!(workbench.live("t").is_none());

    quit_at_deadline(&workbench, id).await;

    release.send(()).expect("finish host cleanup");
    cleanup.await.expect("run ended");
    assert_eq!(
        workbench
            .events("t", 0)
            .expect("events")
            .iter()
            .filter(|stored| stored.event == WbEvent::QueueCancel { seq })
            .count(),
        1
    );
}

#[tokio::test]
async fn quit_during_result_launch_keeps_result_resume_armed() {
    let host = Arc::new(Quiet::default());
    let (workbench, live) = fixture_with(Store::in_memory().expect("store"), host.clone());
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let parent = workbench.record("t").expect("parent");
    let mut child = parent.clone();
    child.summary.id = "child".into();
    child.summary.parent_thread_id = Some("t".into());
    child.native_id = "native-child".into();
    workbench.store().insert_thread(&child).expect("child");
    assert!(workbench.store().arm_result_resume("t").expect("arm result resume"));
    let inner = Arc::downgrade(&workbench.inner);
    *host.during_starting.lock().expect("starting hook") = Some(Box::new(move || {
        use std::sync::atomic::Ordering::SeqCst;
        let inner = inner.upgrade().expect("workbench");
        let _lives = inner.live.lock().expect("registry");
        // Shutdown has closed registration and is about to stop the registered runs.
        inner.shutdown.store(crate::Shutdown::Quit as u8, SeqCst);
    }));

    assert!(
        !workbench
            .start(parent, user_input("child result"), 1, StartTurn::IDLE_RESULT, 0, None)
            .await
            .expect("cancel result launch")
    );
    assert!(workbench.reader().result_resume_armed("t").expect("result resume"));
    assert_eq!(
        workbench.record("t").expect("parent").summary.status,
        ThreadStatus::Idle
    );
    assert!(
        !workbench
            .events("t", 0)
            .expect("events")
            .iter()
            .any(|row| matches!(row.event, WbEvent::Error { .. }))
    );
}

#[test]
fn a_settings_write_waits_for_cleanup_after_its_sequence_check() {
    use crate::{Change, ThreadPatch};
    use std::time::Duration;

    let (workbench, live) = fixture();
    live.mark_reaped();
    std::thread::scope(|threads| {
        let cleanup = live.status_lock();
        let old = Change::Model(Some("old".into()));
        assert!(live.state().newer(1, &old));
        live.state().said = 1;
        let setting = threads.spawn(|| {
            workbench
                .update(
                    "t",
                    ThreadPatch {
                        model: Some(Some("new".into())),
                        ..Default::default()
                    },
                )
                .expect("save newer setting")
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while live.state().said == 1 {
            assert!(Instant::now() < deadline, "settings update did not reach admission");
            std::thread::yield_now();
        }
        workbench
            .change("t", |record| old.apply(record))
            .expect("finish cleanup write");
        drop(cleanup);
        assert_eq!(setting.join().expect("settings update").model.as_deref(), Some("new"));
    });
    assert_eq!(
        workbench.record("t").expect("session").summary.model.as_deref(),
        Some("new")
    );
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_update_cannot_launch_an_expired_inbox_carrier() {
    use crate::linked::inbox::InboxAdmission;

    let (workbench, live) = fixture();
    workbench.finish("t", &live, (0, None), Instant::now()).await;
    let id = queue_inbox_message(&workbench);
    let mut admission = InboxAdmission::begin(&workbench, "t").expect("admit inbox delivery");
    let seq = admission.log(inbox_carrier(id)).expect("log carrier").seq;
    workbench.reserve_update_restart().expect("reserve update");
    workbench.shutdown_for_update().await;
    workbench.cancel_update_restart();

    assert!(!workbench.shutting_down());
    assert_eq!(
        workbench
            .start(
                workbench.record("t").expect("session"),
                user_input("expired carrier"),
                seq,
                StartTurn::INBOX,
                0,
                None,
            )
            .await
            .expect_err("refuse expired carrier"),
        crate::turn_error::TurnError::Quit,
    );
}
