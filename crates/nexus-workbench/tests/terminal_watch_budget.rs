//! A session's watch notice budget and what changes it.

use crate::support;

use nexus_workbench::event::Sender;
use nexus_workbench::{Config, Limits, Subsessions, WatchNoticeLimit};
use serde_json::json;
use support::watch::*;
use support::*;

/// Waits until the delivery attempt of every command that already ended has finished. Nexus delivers notices one at a
/// time, in the order the commands ended (`ExitQueue`), so a marker in another session arrives only after them. Without
/// it, a person's reset could run before the attempt checks the budget, and an over-budget notice would go out.
async fn settled(wb: &nexus_workbench::Workbench, other: &str, name: &str) {
    marker(wb, other, name).await;
}

fn rows(wb: &nexus_workbench::Workbench, thread_id: &str) -> usize {
    budget_rows(&wb.events(thread_id, 0).expect("events"))
}

fn ten() -> WatchNoticeLimit {
    WatchNoticeLimit::try_from(Some(10)).expect("valid limit")
}

/// With no limit set, every watched command's exit wakes the session: past the 10 the old default allowed, no watch is
/// refused and no limit row is written. An agent that ends its turn to wait for a command always hears back.
#[tokio::test]
async fn with_no_limit_set_every_watched_exit_wakes_the_session() {
    let s = setup_terminal("watch-default-unlimited");
    let thread = idle_session(&s).await;
    let wb = &s.workbench;

    for n in 1..=12 {
        let id = format!("u-{n}");
        let started = wb
            .terminal(
                &thread.id,
                "run",
                serde_json::json!({"command": format!("printf '{id}'"), "request_id": id, "watch": true}),
                false,
            )
            .await
            .expect("terminal_run");
        assert!(started.get("watch").is_none(), "the watch is not refused: {started}");
        wait_for(wb, &thread.id, |e| {
            watch_notices(e).len() == n && turn_ends(e).len() == n + 1
        })
        .await;
    }
    assert_eq!(rows(wb, &thread.id), 0, "no limit row");

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// With a limit of 10, a session receives at most 10 watch notices. `queue` (PR watcher) and linked `send_from` do not
/// reset the budget; a person-typed message (`send_message`, `send_message_as`, `send_from(..., None)`) resets it. The
/// first drop in each budget period writes one row, later drops write none, and a private command's drop writes the
/// same row.
#[tokio::test]
async fn budget_caps_at_ten_queue_does_not_reset_and_person_message_resets() {
    let s = setup_terminal_with("watch-budget", ten());
    let thread = idle_session(&s).await;
    let other = idle_session(&s).await;
    let wb = &s.workbench;

    for n in 1..=10 {
        run_watched(wb, &thread.id, &format!("b-{n}"), &format!("printf 'run-{n}'")).await;
        wait_for(wb, &thread.id, |e| {
            watch_notices(e).len() == n && turn_ends(e).len() == n + 1
        })
        .await;
    }

    // The 11th watch hits the spent budget: `terminal_run` refuses it, and one row says so.
    let eleventh = run_watched(wb, &thread.id, "b-11", "printf 'run-11'").await;
    let events = wait_for(wb, &thread.id, |e| budget_rows(e) == 1).await;
    assert_eq!(watch_notices(&events).len(), 10);
    // Unwatched, it would be named by the reminder of a turn that ends while it runs.
    wait_command_ended(wb, &thread.id, &eleventh).await;

    // PR watcher's `queue` does NOT reset the budget. The 12th drop writes no row.
    wb.queue(&thread.id, "checks failed").await.expect("queue");
    wait_for(wb, &thread.id, |e| turn_ends(e).len() == 12).await;
    let twelfth = run_watched(wb, &thread.id, "b-12", "printf 'run-12'").await;
    wait_command_ended(wb, &thread.id, &twelfth).await;

    // `send_from` with a sender does NOT reset the budget.
    wb.send_from(
        &thread.id,
        "peer ping",
        vec![],
        Some(Sender::Session {
            thread_id: "t_other".into(),
            title: "Peer".into(),
        }),
    )
    .await
    .expect("send_from peer");
    wait_for(wb, &thread.id, |e| turn_ends(e).len() == 13).await;
    let thirteenth = run_watched(wb, &thread.id, "b-13", "printf 'run-13'").await;
    wait_command_ended(wb, &thread.id, &thirteenth).await;
    settled(wb, &other.id, "settled-13").await;
    assert_eq!(rows(wb, &thread.id), 1, "the 12th and 13th drops write no row");

    // Person-typed `send_message` resets the budget: the next notice is the 11th, and none of runs 11 to 13 sent one.
    wb.send_message(&thread.id, "keep going", vec![])
        .await
        .expect("person send_message");
    wait_for(wb, &thread.id, |e| turn_ends(e).len() == 14).await;
    // The marker's notice is the 11th, and the last (`marker` checks it).
    let notices = marker(wb, &thread.id, "run-14").await;
    assert_eq!(notices.len(), 11, "{notices:?}");

    // Spend the rest of the refreshed budget, then verify `send_message_as(..., queued: true)` and
    // `send_from(..., None)` also reset it. Each period's first drop writes a row again.
    let mut expected_notices = 11;
    let mut expected_turns = 15;
    let mut expected_rows = 1;
    wait_for(wb, &thread.id, |e| turn_ends(e).len() == expected_turns).await;
    for (reset_name, reset_kind) in [("send_message_as", 0u8), ("send_from_none", 1u8)] {
        let remaining = 10 - (expected_notices % 10);
        for k in 0..remaining {
            let id = format!("{reset_name}-fill-{k}");
            run_watched(wb, &thread.id, &id, &format!("printf '{id}'")).await;
            expected_notices += 1;
            expected_turns += 1;
            wait_for(wb, &thread.id, |e| {
                watch_notices(e).len() == expected_notices && turn_ends(e).len() == expected_turns
            })
            .await;
        }
        // The first drop of this period, private in the first round: the same row, with no private data.
        let gate = s.root.join(format!("{reset_name}-gate"));
        let blocked = run_watched(
            wb,
            &thread.id,
            &format!("{reset_name}-blocked"),
            &gated(&gate, "printf 'SECRET_BLOCKED'"),
        )
        .await;
        if reset_kind == 0 {
            wb.terminal(&thread.id, "private", serde_json::json!({"id": blocked}), true)
                .await
                .expect("mark private");
        }
        open(&gate);
        expected_rows += 1;
        wait_for(wb, &thread.id, |e| budget_rows(e) == expected_rows).await;
        wait_command_ended(wb, &thread.id, &blocked).await;

        if reset_kind == 0 {
            wb.send_message_as(&thread.id, "queued by person", vec![], "", true)
                .await
                .expect("send_message_as");
        } else {
            wb.send_from(&thread.id, "typed via send_from", vec![], None)
                .await
                .expect("send_from None");
        }
        expected_turns += 1;
        wait_for(wb, &thread.id, |e| turn_ends(e).len() == expected_turns).await;

        let after_id = format!("{reset_name}-after");
        let notices = marker(wb, &thread.id, &after_id).await;
        expected_notices += 1;
        expected_turns += 1;
        assert_eq!(notices.len(), expected_notices, "{notices:?}");
        wait_for(wb, &thread.id, |e| turn_ends(e).len() == expected_turns).await;
    }
    let events = wb.events(&thread.id, 0).expect("events");
    assert_eq!(budget_rows(&events), 3);
    assert!(!format!("{events:?}").contains("SECRET_BLOCKED"));

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// With a limit of 10, a notice the agent could not take gives its slot back: ten more notices still arrive with no reset between.
#[tokio::test]
async fn a_refused_notice_gives_its_budget_slot_back() {
    let s = setup_terminal_with("watch-refund", ten());
    let thread = idle_session(&s).await;
    let wb = &s.workbench;

    // A stopped agent is woken by its notice, but an archived session's is not: the notice reaches no one.
    wb.restart(&thread.id).expect("restart");
    until_stopped(wb, &thread.id).await;
    let archive = |archived| {
        wb.update(
            &thread.id,
            nexus_workbench::ThreadPatch {
                archived: Some(archived),
                ..Default::default()
            },
        )
        .expect("archive")
    };
    archive(true);
    let refused = run_watched(wb, &thread.id, "rf-0", "printf 'nobody-listens'").await;
    let events = wait_for(wb, &thread.id, |e| !undelivered(e).is_empty()).await;
    assert!(undelivered(&events)[0].contains(&refused));
    archive(false);

    // `queue` starts the agent again and leaves the budget as it is.
    wb.queue(&thread.id, "wake up").await.expect("queue");
    wait_for(wb, &thread.id, |e| turn_ends(e).len() == 2).await;
    for n in 1..=10 {
        run_watched(wb, &thread.id, &format!("rf-{n}"), &format!("printf 'refund-{n}'")).await;
        wait_for(wb, &thread.id, |e| {
            watch_notices(e).len() == n && turn_ends(e).len() == n + 2
        })
        .await;
    }

    s.workbench.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

/// With the budget spent, `terminal_run` still runs a watched command, but refuses the watch and says so: the agent
/// knows no notice will come, and nothing waits for one.
#[tokio::test]
async fn terminal_run_over_the_limit_refuses_the_watch_and_runs() {
    let limit = WatchNoticeLimit::try_from(Some(1)).expect("valid limit");
    let s = setup_with("watch-refused", Limits::default(), false, |config| Config {
        terminal: true,
        shell: nexus_workbench::process::Shell::sh(),
        watch_notice_limit: limit,
        ..config
    });
    let thread = idle_session(&s).await;
    let wb = &s.workbench;

    let watched = wb
        .terminal(
            &thread.id,
            "run",
            serde_json::json!({"command": "printf first", "request_id": "first", "watch": true}),
            false,
        )
        .await
        .expect("terminal_run");
    assert!(watched.get("watch").is_none(), "{watched}");
    let id = watched["id"].as_str().expect("id").to_string();
    wait_for(wb, &thread.id, |e| {
        watch_notices(e).iter().any(|notice| is_notice_for(notice, &id, 0))
    })
    .await;

    let gate = s.root.join("refused-gate");
    let refused = wb
        .terminal(
            &thread.id,
            "run",
            serde_json::json!({"command": gated(&gate, "printf refused"), "request_id": "refused", "watch": true}),
            false,
        )
        .await
        .expect("terminal_run");
    assert_eq!(refused["watch"], "refused", "{refused}");
    let note = refused["watchNote"].as_str().unwrap_or_default();
    assert!(
        note.contains("no notice will come") && note.contains("terminal_read"),
        "{note}"
    );
    assert!(
        matches!(refused["status"].as_str(), Some("starting" | "running")),
        "the command still runs: {refused}"
    );
    // The refusal writes the period's one row at once, before the command ends.
    assert_eq!(rows(wb, &thread.id), 1);

    let id = refused["id"].as_str().expect("id").to_string();
    open(&gate);
    wait_command_ended(wb, &thread.id, &id).await;
    let other = idle_session(&s).await;
    settled(wb, &other.id, "settled-refused").await;
    let events = wb.events(&thread.id, 0).expect("events");
    assert_eq!(watch_notices(&events).len(), 1, "no notice for the refused watch");
    assert_eq!(budget_rows(&events), 1);

    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn retrying_a_refused_handoff_keeps_it_unwatched_after_a_budget_reset() {
    let limit = WatchNoticeLimit::try_from(Some(1)).expect("valid limit");
    let s = setup_terminal_with("watch-handoff-refused", limit);
    let thread = idle_session(&s).await;
    let wb = &s.workbench;
    marker(wb, &thread.id, "spend-budget").await;
    wait_for(wb, &thread.id, |events| turn_ends(events).len() == 2).await;

    let args = json!({"command": "exit 0", "request_id": "handoff", "reason": "Run the check"});
    let refused = wb
        .terminal(&thread.id, "request_user", args.clone(), false)
        .await
        .expect("stage the handoff");
    assert_eq!(refused["status"], "awaitingUser", "{refused}");
    assert_eq!(refused["watch"], "refused", "{refused}");
    assert!(refused["watchNote"].as_str().is_some(), "{refused}");

    wb.send_message(&thread.id, "continue", vec![])
        .await
        .expect("reset the budget");
    wait_for(wb, &thread.id, |events| turn_ends(events).len() == 3).await;
    let retry = wb
        .terminal(&thread.id, "request_user", args, false)
        .await
        .expect("retry the handoff");
    assert_eq!(retry["id"], refused["id"]);
    assert_eq!(retry["watch"], "refused", "{retry}");

    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[tokio::test]
async fn a_live_limit_change_applies_to_the_next_exit() {
    let limit = WatchNoticeLimit::try_from(Some(1)).expect("valid limit");
    let s = setup_with("watch-limit-change", Limits::default(), false, |config| Config {
        terminal: true,
        shell: nexus_workbench::process::Shell::sh(),
        watch_notice_limit: limit,
        ..config
    });
    let thread = idle_session(&s).await;
    let other = idle_session(&s).await;
    let wb = &s.workbench;

    // Started while the budget has room, so it is watched; it exits after the budget is spent.
    let gate = s.root.join("cap-change-gate");
    let pending = run_watched(wb, &thread.id, "pending", &gated(&gate, "printf pending")).await;
    assert_eq!(marker(wb, &thread.id, "first").await.len(), 1);
    run_watched(wb, &thread.id, "capped", "printf capped").await;
    let events = wait_for(wb, &thread.id, |e| budget_rows(e) == 1).await;
    assert_eq!(watch_notices(&events).len(), 1);
    assert_eq!(marker(wb, &other.id, "separate-budget").await.len(), 1);

    wb.set_subsessions(Subsessions {
        watch_notice_limit: WatchNoticeLimit::UNLIMITED,
        ..Default::default()
    });
    open(&gate);
    let events = wait_for(wb, &thread.id, |e| {
        watch_notices(e).iter().any(|notice| is_notice_for(notice, &pending, 0))
    })
    .await;
    assert_eq!(watch_notices(&events).len(), 2);
    for n in 3..=12 {
        assert_eq!(marker(wb, &thread.id, &format!("unlimited-{n}")).await.len(), n);
    }

    // A finite limit still counts notices delivered while the limit was Unlimited.
    wb.set_subsessions(Subsessions {
        watch_notice_limit: WatchNoticeLimit::try_from(Some(12)).expect("valid limit"),
        ..Default::default()
    });
    run_watched(wb, &thread.id, "capped-again", "printf capped").await;
    let events = wait_for(wb, &thread.id, |e| budget_rows(e) == 2).await;
    assert_eq!(watch_notices(&events).len(), 12);

    let dropped = run_watched(wb, &thread.id, "still-capped", "printf capped").await;
    wait_command_ended(wb, &thread.id, &dropped).await;
    settled(wb, &other.id, "settled-after-change").await;
    let events = wb.events(&thread.id, 0).expect("events");
    assert_eq!(watch_notices(&events).len(), 12);
    assert_eq!(budget_rows(&events), 2);

    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
