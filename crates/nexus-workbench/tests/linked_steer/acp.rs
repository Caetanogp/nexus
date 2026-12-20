use super::*;
use nexus_workbench::event::Decision;

async fn finish_prompt(wb: &nexus_workbench::Workbench, child: &str, request: &str) {
    wb.answer(child, request, Decision::Allow, None, None, None)
        .await
        .expect("complete fake command");
}

fn starts(events: &[StoredEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event.event, WbEvent::TurnStart { .. }))
        .count()
}

async fn check_parent_steer(agent: SessionAgent, stop: bool) {
    let s = setup(&format!("steer-{}-stop-{stop}", agent.as_str()), bounded());
    let wb = &s.workbench;
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let child = wb
        .start_child(&lead.id, start_named(agent, "Fixer", "run steer-probe"))
        .await
        .expect("start ACP child");
    let request = approval(wb, &child.id).await;

    let steer = "Stop editing notes.txt.";
    let expected = marked_steer(&lead, steer);
    let sent = wb
        .message_session(&lead.id, &child.id, steer)
        .await
        .expect("send steer");
    assert_eq!(sent.status, MessageStatus::Steered);
    let id = sent.message_id.expect("inbox id");
    let events = wait_for(wb, &child.id, |events| {
        events.iter().any(|event| {
            matches!(&event.event, WbEvent::User { inbox_ids, .. } if inbox_ids == &[id])
                && events
                    .iter()
                    .any(|steer| matches!(steer.event, WbEvent::QueueSteer { seq } if seq == event.seq))
        })
    })
    .await;
    assert_eq!(starts(&events), 1);
    assert!(turn_ends(&events).is_empty());
    assert_eq!(
        users(&events).last(),
        Some(&(
            expected.clone(),
            Some(Sender::Session {
                thread_id: lead.id.clone(),
                title: lead.title.clone()
            })
        ))
    );

    if stop {
        wb.interrupt(&child.id).expect("cancel steered prompt");
    } else {
        finish_prompt(wb, &child.id, &request).await;
    }
    let events = wait_for(wb, &child.id, |events| turn_ends(events).len() == 1).await;
    assert_eq!(starts(&events), 1);
    let status = if stop {
        TurnStatus::Interrupted
    } else {
        TurnStatus::Completed
    };
    assert_eq!(turn_ends(&events), [status]);
    assert!(
        texts(&events)
            .iter()
            .any(|text| text.contains(&format!("Steered input: {expected}")))
    );

    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn a_parent_steers_a_running_opencode_child_at_its_next_step() {
    check_parent_steer(SessionAgent::Opencode, false).await;
}

async fn check_inbox_fallback(agent: SessionAgent, setting: &str, response: &str) {
    let s = setup(&format!("steer-refused-{}-{response}", agent.as_str()), bounded());
    s.host
        .extra
        .lock()
        .expect("fixture environment")
        .insert(setting.into(), response.into());
    let wb = &s.workbench;
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let child = wb
        .start_child(&lead.id, start_named(agent, "Fixer", "run steer-probe"))
        .await
        .expect("start ACP child");
    let request = approval(wb, &child.id).await;

    let sent = wb
        .message_session(&lead.id, &child.id, "Stop editing notes.txt.")
        .await
        .expect("send message");
    let id = sent.message_id.expect("inbox id");
    assert_eq!(sent.status, MessageStatus::Queued);
    assert_eq!(turns_left(&s, &lead.id), Some(11));
    assert_eq!(
        wb.message_status(&lead.id, &child.id, id).expect("status"),
        nexus_workbench::MessageProgress::Queued
    );
    let events = wb.events(&child.id, 0).expect("events");
    if setting == "FAKE_OPENCODE_NO_STEERING" {
        assert!(
            !events
                .iter()
                .any(|event| { matches!(&event.event, WbEvent::User { inbox_ids, .. } if inbox_ids.contains(&id)) })
        );
    }
    let rows: Vec<_> = events
        .iter()
        .map(|event| (event.seq, event.at, event.event.clone()))
        .collect();
    assert!(nexus_workbench::queued_delivery::Queue::of(&rows).waiting.is_empty());
    assert_eq!(starts(&events), 1);
    assert!(turn_ends(&events).is_empty());

    finish_prompt(wb, &child.id, &request).await;
    let events = wait_for(wb, &child.id, |events| turn_ends(events).len() == 2).await;
    assert_eq!(starts(&events), 2);
    assert!(!texts(&events).iter().any(|text| text.contains("Steered input:")));
    assert!(
        users(&events)
            .iter()
            .any(|(text, _)| text.contains("relation=\"parent\">Stop editing notes.txt."))
    );
    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[cfg(feature = "opencode")]
#[tokio::test]
async fn refused_opencode_steers_wait_in_the_inbox() {
    for response in ["error", "promptRequired"] {
        check_inbox_fallback(SessionAgent::Opencode, "FAKE_ACP_STEER_REPLY", response).await;
    }
    check_inbox_fallback(SessionAgent::Opencode, "FAKE_OPENCODE_NO_STEERING", "1").await;
}

#[cfg(unix)]
async fn check_nudge_and_watch(agent: SessionAgent) {
    let s = setup_with(&format!("steer-tools-{}", agent.as_str()), bounded(), true, |config| {
        Config {
            inbox_nudge: true,
            terminal: true,
            shell: nexus_workbench::process::Shell::sh(),
            ..config
        }
    });
    let wb = &s.workbench;
    let lead = root(
        &s,
        NewThread {
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "Lead")
        },
    )
    .await;
    let worker = wb
        .create_thread(NewThread {
            agent,
            permission_mode: PermissionMode::BypassPermissions,
            ..new_root(&s.project, "run steer-probe")
        })
        .await
        .expect("start ACP peer");
    let request = approval(wb, &worker.id).await;

    let sent = wb
        .message_session(&lead.id, &worker.id, "Private message contents.")
        .await
        .expect("message peer");
    assert_eq!(sent.status, MessageStatus::Queued);
    wait_for(wb, &worker.id, |events| {
        events.iter().any(|event| {
            matches!(&event.event, WbEvent::User { text, .. } if text.contains("waits in your inbox"))
                && events
                    .iter()
                    .any(|steer| matches!(steer.event, WbEvent::QueueSteer { seq } if seq == event.seq))
        })
    })
    .await;
    let cmd = run_watched(wb, &worker.id, "steer-watch", "printf 'watch output'").await;
    let recorded = s.host.memory.join("steers");
    until("the nudge and watched exit reach the agent", || {
        std::fs::read_to_string(&recorded).is_ok_and(|text| text.contains("waits in your inbox") && text.contains(&cmd))
    })
    .await;
    let sent = std::fs::read_to_string(recorded).expect("steers");
    assert!(!sent.contains("Private message contents."));
    let events = wb.events(&worker.id, 0).expect("events");
    assert!(turn_ends(&events).is_empty());
    assert_eq!(starts(&events), 1);
    assert_eq!(watch_notices(&events).len(), 1);
    finish_prompt(wb, &worker.id, &request).await;

    let events = wait_for(wb, &worker.id, |events| turn_ends(events).len() == 2).await;
    assert_eq!(starts(&events), 2);
    assert!(
        users(&events)
            .iter()
            .any(|(text, _)| text.contains("Private message contents."))
    );
    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}

#[cfg(all(unix, feature = "opencode"))]
#[tokio::test]
async fn opencode_receives_inbox_nudges_and_watched_exits_mid_turn() {
    check_nudge_and_watch(SessionAgent::Opencode).await;
}

#[tokio::test]
async fn in_flight_steer_blocks_edits_and_newer_steers_from_the_same_parent() {
    let s = setup("steer-in-flight", bounded());
    s.host
        .extra
        .lock()
        .expect("fixture environment")
        .insert("FAKE_ACP_STEER_REPLY".into(), "hold".into());
    let wb = &s.workbench;
    let lead = root(&s, new_root(&s.project, "Lead")).await;
    let child = wb
        .start_child(
            &lead.id,
            start_named(SessionAgent::Opencode, "Fixer", "run steer-probe"),
        )
        .await
        .expect("start OpenCode child");
    let request = approval(wb, &child.id).await;
    let send = {
        let (wb, lead, child) = (wb.clone(), lead.id.clone(), child.id.clone());
        nexus_task::spawn(async move { wb.send_to_session(&lead, &child, "Redirect", Some("first")).await })
    };
    until("OpenCode receives the steer", || s.host.memory.join("steers").exists()).await;
    let first = wb
        .send_to_session(&lead.id, &child.id, "Redirect", Some("first"))
        .await
        .expect("retry");
    assert_eq!(first.status, MessageStatus::Queued);
    let id = first.message_id.expect("inbox id");
    for edit in [MessageEdit::Rewrite("Updated redirect".into()), MessageEdit::Cancel] {
        let error = wb
            .edit_message(&lead.id, &child.id, id, edit)
            .expect_err("steer is in flight");
        assert!(error.message.contains("steer is in flight"), "{error}");
    }

    let second = wb
        .message_session(&lead.id, &child.id, "Check the diff")
        .await
        .expect("send newer message");
    assert_eq!(second.status, MessageStatus::Queued);
    let events = wb.events(&child.id, 0).expect("events");
    let second = second.message_id.expect("newer inbox id");
    assert!(
        !events
            .iter()
            .any(|event| { matches!(&event.event, WbEvent::User { inbox_ids, .. } if inbox_ids.contains(&second)) })
    );

    finish_prompt(wb, &child.id, &request).await;
    let events = wait_for(wb, &child.id, |events| turn_ends(events).len() == 2).await;
    assert!(
        users(&events).iter().any(|(text, _)| {
            text.find("Redirect")
                .zip(text.find("Check the diff"))
                .is_some_and(|(first, second)| first < second)
        }),
        "the inbox delivers both messages in order after the unanswered steer"
    );
    assert_ne!(
        send.await.expect("join send").expect("settle send").status,
        MessageStatus::Steered
    );
    wb.shutdown().await;
    let _ = std::fs::remove_dir_all(&s.root);
}
