use std::sync::Arc;

use nexus_workbench::{HandOff, ThreadPatch, Workbench};
use tokio::sync::Semaphore;

use super::*;

#[path = "restart/review.rs"]
mod review;

async fn working_crew(name: &str) -> (Setup, String, String) {
    let s = reaper_setup(name);
    let lead = root(&s, new_root(&s.project, "Coordinate")).await.id;
    let child = s
        .workbench
        .start_child(
            &lead,
            nexus_workbench::StartChild {
                title: Some("Build".into()),
                ..child(SessionAgent::Claude, "relay Check the build")
            },
        )
        .await
        .expect("start child")
        .id;
    wait_for(&s.workbench, &child, |events| {
        events.iter().any(|row| matches!(row.event, WbEvent::Read { .. })) && turn_ends(events).is_empty()
    })
    .await;
    assert!(s.workbench.is_live(&lead));
    (s, lead, child)
}

async fn wait_for_report(workbench: &Workbench, lead: &str, child: &str, report: &str) {
    wait_for(workbench, lead, |events| {
        events
            .iter()
            .position(|row| {
                matches!(&row.event, WbEvent::User {
                text, from: Some(Sender::Session { thread_id, .. }), ..
            } if text.starts_with(RESULTS_HEADER) && text.contains(report) && thread_id == child)
            })
            .is_some_and(|at| turn_ends(&events[at..]).contains(&TurnStatus::Completed))
            && !has_result(workbench, lead, child)
    })
    .await;
}

async fn report_and_wait(workbench: &Workbench, lead: &str, child: &str, report: &str) {
    workbench.report_to_parent(child, report).expect("report");
    wait_for_report(workbench, lead, child, report).await;
}

async fn settled_crew(s: &Setup) -> (String, String) {
    let lead = root(s, new_root(&s.project, "Coordinate")).await.id;
    let child = finished_child(s, &lead, child(SessionAgent::Claude, "Build it"))
        .await
        .id;
    wait_for(&s.workbench, &lead, |events| turn_ends(events).len() == 2).await;
    no_pending(s, &lead, &child).await;
    (lead, child)
}

fn armed(s: &Setup, lead: &str) -> bool {
    rusqlite::Connection::open(s.root.join("workbench.sqlite3"))
        .expect("open workbench database")
        .query_row("select idle_reaped = 1 from threads where id = ?1", [lead], |row| {
            row.get(0)
        })
        .expect("read result resume flag")
}

async fn assert_no_sweep_resume(s: &Setup, reopened: &Workbench, lead: &str, child: &str) {
    assert!(!armed(s, lead));
    let launches = launches_of(s, lead).len();
    reopened.reap_idle();
    let resumed = until("unexpected automatic launch", || launches_of(s, lead).len() > launches);
    assert!(tokio::time::timeout(Duration::from_millis(250), resumed).await.is_err());
    assert_eq!(launches_of(s, lead).len(), launches);
    assert!(!reopened.is_live(lead));
    assert!(has_result(reopened, lead, child));
}

#[tokio::test]
async fn a_report_after_a_quit_resumes_a_parent_that_was_never_reaped() {
    let (s, lead, child) = working_crew("report-after-quit").await;
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &lead, &child, "The build is blocked").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[test]
fn a_report_after_a_crash_resumes_the_parent() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("start test runtime");
    let (mut s, lead, child) = runtime.block_on(working_crew("report-after-crash"));
    // Dropping the runtime drops the process tasks without running Workbench::shutdown or finish.
    drop(runtime);
    s.workbench = reopen(&s, bounded());

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("start test runtime");
    runtime.block_on(async {
        report_and_wait(&s.workbench, &lead, &child, "The build is blocked").await;
        cross::done(s).await;
    });
}

fn set_resume_flag(s: &Setup, id: &str, value: i64) {
    rusqlite::Connection::open(s.root.join("workbench.sqlite3"))
        .expect("open workbench database")
        .execute(
            "update threads set idle_reaped = ?2 where id = ?1",
            rusqlite::params![id, value],
        )
        .expect("write result resume flag");
}

#[tokio::test]
async fn a_parent_whose_agent_crashed_resumes_for_a_child_result() {
    let s = reaper_setup("crashed-parent");
    let (lead, child) = settled_crew(&s).await;
    // The turn a crash resumes crashes too, so the parent's agent stays ended.
    s.host
        .extra
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert("FAKE_CLAUDE_CRASH_ON_CONTINUE".into(), "1".into());
    s.workbench.send(&lead, "crash now").await.expect("crash the parent");
    wait_for(&s.workbench, &lead, |events| {
        events.iter().any(|e| matches!(e.event, WbEvent::Error { .. }))
    })
    .await;
    until_stopped(&s.workbench, &lead).await;
    assert!(armed(&s, &lead));
    report_and_wait(&s.workbench, &lead, &child, "The build is blocked").await;
    s.workbench.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_startup_arms_a_parent_nothing_held_and_never_one_the_person_stopped() {
    let s = reaper_setup("startup-arms-unset");
    let (lead, child) = settled_crew(&s).await;
    let (stopped, stopped_child) = settled_crew(&s).await;
    s.workbench.stop(&stopped).expect("stop parent");
    until_stopped(&s.workbench, &stopped).await;
    s.workbench.shutdown().await;
    // A parent whose run ended before anything armed it, as one whose agent ended while it was not live.
    set_resume_flag(&s, &lead, 0);

    let reopened = reopen(&s, bounded());
    assert!(armed(&s, &lead));
    reopened
        .report_to_parent(&stopped_child, "Pending report")
        .expect("report");
    report_and_wait(&reopened, &lead, &child, "Ready for review").await;
    assert_no_sweep_resume(&s, &reopened, &stopped, &stopped_child).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_stopped_parent_stays_stopped_across_a_restart() {
    let s = reaper_setup("stopped-across-restart");
    let (lead, child) = settled_crew(&s).await;
    assert!(armed(&s, &lead));
    s.workbench.stop(&lead).expect("stop parent");
    until_stopped(&s.workbench, &lead).await;
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    reopened.report_to_parent(&child, "Pending report").expect("report");
    assert_no_sweep_resume(&s, &reopened, &lead, &child).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn creating_the_first_child_under_a_running_parent_arms_it() {
    let s = reaper_setup("first-child-while-live");
    let lead = root(&s, new_root(&s.project, "Coordinate")).await.id;
    assert!(!armed(&s, &lead));
    let worker = root(
        &s,
        NewThread {
            parent: Some(Link {
                thread_id: lead.clone(),
                spawned_by: SPAWNED_BY_CREW.into(),
                group_id: None,
            }),
            worktree: Some(NewWorktree::default()),
            ..new_root(&s.project, "Build it")
        },
    )
    .await
    .id;
    assert!(armed(&s, &lead));
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &lead, &worker, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn reading_a_report_preserves_resume_for_the_next_child() {
    let s = reaper_setup("second-report-after-restart");
    let (lead, first) = settled_crew(&s).await;
    let second = finished_child(&s, &lead, child(SessionAgent::Claude, "Check the docs"))
        .await
        .id;
    wait_for(&s.workbench, &lead, |events| turn_ends(events).len() == 3).await;
    no_pending(&s, &lead, &second).await;
    s.workbench.reap_idle();
    until_stopped(&s.workbench, &lead).await;
    report_and_wait(&s.workbench, &lead, &first, "Build passed").await;
    assert!(armed(&s, &lead));
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &lead, &second, "Docs are ready").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_person_message_rearms_an_interrupted_live_parent() {
    let s = reaper_setup("interrupted-live-parent");
    let (lead, child) = settled_crew(&s).await;
    s.workbench.interrupt(&lead).expect("interrupt parent");
    assert!(s.workbench.is_live(&lead));
    assert!(!armed(&s, &lead));
    s.workbench
        .send(&lead, "Continue the work")
        .await
        .expect("person message");
    answered(&s.workbench, &lead, "Continue the work").await;
    assert_eq!(launches_of(&s, &lead).len(), 1);
    assert!(armed(&s, &lead));
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    report_and_wait(&reopened, &lead, &child, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_paused_or_spend_capped_parent_stays_stopped_after_reopen() {
    for name in ["paused", "spent"] {
        let s = setup(name, bounded());
        let (lead, child) = settled_crew(&s).await;
        assert!(armed(&s, &lead));
        if name == "paused" {
            s.workbench.set_orchestration_limits(Limits {
                max_auto_turns: Some(1),
                ..bounded()
            });
        } else {
            s.workbench.set_orchestration_limits(Limits {
                crew_spend_usd: Some(0.0),
                ..bounded()
            });
            s.workbench
                .send(&child, "Check one more file")
                .await
                .expect("person message");
            answered(&s.workbench, &child, "Check one more file").await;
            assert!(thread(&s.workbench, &lead).crew_tripped);
        }
        assert!(thread(&s.workbench, &lead).crew_paused);
        s.workbench.report_to_parent(&child, "Pending report").expect("report");
        s.workbench.shutdown().await;

        let reopened = reopen(&s, bounded());
        assert_no_sweep_resume(&s, &reopened, &lead, &child).await;
        reopened.shutdown().await;
        cross::done(s).await;
    }
}

#[tokio::test]
async fn unarchiving_does_not_restore_result_resume() {
    let s = reaper_setup("restore-archive");
    let (lead, child) = settled_crew(&s).await;
    assert!(armed(&s, &lead));
    s.workbench.shutdown().await;
    let reopened = reopen(&s, bounded());
    for archived in [true, false] {
        reopened
            .update(
                &lead,
                ThreadPatch {
                    archived: Some(archived),
                    ..Default::default()
                },
            )
            .expect("archive update");
    }
    reopened.report_to_parent(&child, "Pending report").expect("report");
    assert_no_sweep_resume(&s, &reopened, &lead, &child).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_rewound_or_reverted_parent_waits_for_the_person_to_replay_results() {
    for name in ["rewind", "revert"] {
        let s = setup(name, bounded());
        let (lead, child) = settled_crew(&s).await;
        assert!(armed(&s, &lead));
        s.workbench.shutdown().await;
        let reopened = reopen(&s, bounded());
        let events = reopened.events(&lead, 0).expect("events");

        if name == "rewind" {
            let first_message = events
                .iter()
                .find(|row| matches!(&row.event, WbEvent::User { from: None, .. }))
                .expect("first person message");
            reopened.rewind_message(&lead, first_message.seq).await.expect("rewind");
        } else {
            reopened
                .revert_to_turn(&lead, turn_end_seqs(&events)[0])
                .await
                .expect("revert");
        }

        assert_no_sweep_resume(&s, &reopened, &lead, &child).await;
        reopened.shutdown().await;
        cross::done(s).await;
    }
}

#[tokio::test]
async fn a_parent_that_fails_its_first_launch_is_not_armed() {
    let s = setup("failed-first-launch", bounded());
    let gate = Arc::new(Semaphore::new(0));
    *s.host.launch_gate.lock().expect("launch gate") = Some(gate.clone());
    s.host.refuse_next_launch.store(true, Ordering::SeqCst);

    let workbench = s.workbench.clone();
    let new = new_root(&s.project, "Coordinate");
    let starting = nexus_task::spawn(async move { workbench.create_thread(new).await });
    until("the parent is waiting to launch", || {
        !s.host.launches.lock().expect("launches").is_empty()
    })
    .await;
    let lead = s.host.launches.lock().expect("launches")[0].thread_id.clone();
    let worker = s
        .workbench
        .start_child(&lead, child(SessionAgent::Claude, "Build it"))
        .await
        .expect("start child");
    assert!(!armed(&s, &lead));
    gate.add_permits(2);
    let _ = starting.await.expect("join launch");
    wait_for(&s.workbench, &lead, |events| turn_ends(events) == [TurnStatus::Error]).await;
    wait_for(&s.workbench, &worker.id, |events| {
        turn_ends(events) == [TurnStatus::Completed]
    })
    .await;
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    reopened.report_to_parent(&worker.id, "Pending report").expect("report");
    assert_no_sweep_resume(&s, &reopened, &lead, &worker.id).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_failed_handoff_never_arms_the_new_parent() {
    let s = setup("failed-handoff-result-resume", bounded());
    let (lead, child) = settled_crew(&s).await;
    assert!(armed(&s, &lead));
    s.host.refuse_next_launch.store(true, Ordering::SeqCst);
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
        turn_ends(events).contains(&TurnStatus::Error)
    })
    .await;
    s.workbench.shutdown().await;

    let reopened = reopen(&s, bounded());
    assert!(!armed(&s, &lead));
    reopened.report_to_parent(&child, "Pending report").expect("report");
    assert_no_sweep_resume(&s, &reopened, &next.id, &child).await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn moving_a_parent_keeps_result_resume_armed() {
    let s = setup("move-keeps-result-resume", bounded());
    let (lead, child) = settled_crew(&s).await;
    assert!(armed(&s, &lead));
    s.workbench.move_to_worktree(&lead).await.expect("move to worktree");
    assert!(!s.workbench.is_live(&lead));
    report_and_wait(&s.workbench, &lead, &child, "The work is ready").await;
    cross::done(s).await;
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn lowering_permissions_keeps_a_stopped_descendant_armed() {
    use nexus_workbench::event::PermissionMode;

    let s = setup(
        "lower-keeps-result-resume",
        Limits {
            max_depth: Some(2),
            ..bounded()
        },
    );
    let lead = root(&s, new_root(&s.project, "Coordinate")).await.id;
    let middle = finished_child(
        &s,
        &lead,
        nexus_workbench::StartChild {
            permission_mode: Some(PermissionMode::AcceptEdits),
            ..child(SessionAgent::Opencode, "Lead the builders")
        },
    )
    .await
    .id;
    let leaf = finished_child(&s, &middle, child(SessionAgent::Claude, "Build it"))
        .await
        .id;
    wait_for(&s.workbench, &middle, |events| turn_ends(events).len() == 2).await;
    assert!(armed(&s, &middle));

    s.workbench
        .update(
            &lead,
            ThreadPatch {
                permission_mode: Some(PermissionMode::Plan),
                ..Default::default()
            },
        )
        .expect("lower permissions");
    until_stopped(&s.workbench, &middle).await;
    assert!(armed(&s, &middle));
    assert_eq!(
        thread(&s.workbench, &leaf).parent_thread_id.as_deref(),
        Some(middle.as_str())
    );
    cross::done(s).await;
}

#[tokio::test]
async fn shutdown_leaves_pending_results_for_the_next_workbench() {
    let (s, lead, child) = working_crew("report-pending-at-shutdown").await;
    s.workbench
        .send(&lead, "relay Plan the review")
        .await
        .expect("start parent turn");
    wait_for(&s.workbench, &lead, |events| {
        events
            .iter()
            .filter(|row| matches!(row.event, WbEvent::TurnStart { .. }))
            .count()
            == 2
    })
    .await;
    s.workbench
        .report_to_parent(&child, "Ready for review")
        .expect("report");
    assert!(has_result(&s.workbench, &lead, &child));
    s.workbench.shutdown().await;
    assert_eq!(launches_of(&s, &lead).len(), 1);
    assert!(!s.workbench.is_live(&lead));

    let reopened = reopen(&s, bounded());
    reopened.reap_idle();
    wait_for_report(&reopened, &lead, &child, "Ready for review").await;
    reopened.shutdown().await;
    cross::done(s).await;
}

#[tokio::test]
async fn a_startup_sweep_limits_concurrent_resumes_and_later_sweeps_take_the_rest() {
    let s = setup("bounded-result-resumes", bounded());
    let mut crews = Vec::new();
    for _ in 0..7 {
        crews.push(settled_crew(&s).await);
    }
    s.workbench.shutdown().await;
    for (_, child) in &crews {
        s.workbench.report_to_parent(child, "Ready for review").expect("report");
    }
    let before = s.host.launches.lock().expect("launches").len();
    let gate = Arc::new(Semaphore::new(0));
    *s.host.launch_gate.lock().expect("launch gate") = Some(gate.clone());
    let reopened = reopen(&s, bounded());
    reopened.reap_idle();
    let launched = || s.host.launches.lock().expect("launches").len() - before;
    until("the first four resumes reach the launch gate", || launched() >= 4).await;
    reopened.reap_idle();
    assert!(
        tokio::time::timeout(Duration::from_millis(200), until("a fifth launch", || launched() > 4))
            .await
            .is_err()
    );
    assert_eq!(launched(), 4);

    *s.host.launch_gate.lock().expect("launch gate") = None;
    gate.add_permits(4);
    until("the first batch of reports is read", || {
        crews
            .iter()
            .filter(|(lead, child)| !has_result(&reopened, lead, child))
            .count()
            == 4
    })
    .await;
    reopened.reap_idle();
    for (lead, child) in &crews {
        wait_for_report(&reopened, lead, child, "Ready for review").await;
    }
    assert_eq!(launched(), crews.len());
    reopened.shutdown().await;
    cross::done(s).await;
}
